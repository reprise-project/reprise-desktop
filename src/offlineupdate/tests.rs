use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::dialog::Style;
use crate::harness::Harness;
use crate::lockview::Origin;
use reprisekit::controls::endsession::Goal;
use reprisekit::powerpanel::UpdatesBox;

/// Answers its status with `status`, Trigger with `answer` and Cancel with `cancel`, the computer
/// going down while `down`, and records its calls.
struct Fake {
    status: Option<Status>,
    answer: Answer,
    cancel: Answer,
    down: AtomicBool,
    calls: Mutex<Vec<String>>,
}

impl Fake {
    /// An update prepared, `triggered` elsewhere or not, and Trigger and Cancel answering `answer`.
    fn new(triggered: bool, answer: Answer) -> Arc<Fake> {
        let status = Some(Status { prepared: true, triggered });
        Fake::with(status, answer.clone(), answer)
    }

    fn with(status: Option<Status>, answer: Answer, cancel: Answer) -> Arc<Fake> {
        Arc::new(Fake {
            status,
            answer,
            cancel,
            down: AtomicBool::new(false),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }

    fn call(&self, what: &str) {
        self.calls.lock().unwrap().push(what.into());
    }
}

impl Bus for Fake {
    fn status(&self) -> Option<Status> {
        self.call("status");
        self.status
    }
    fn trigger(&self, after: After, _: bool) -> Answer {
        self.call(after.action());
        self.answer.clone()
    }
    fn cancel(&self, _: bool) -> Answer {
        self.call("cancel");
        self.cancel.clone()
    }
    fn shutting_down(&self) -> bool {
        self.call("down");
        self.down.load(Ordering::SeqCst)
    }
}

type Ran = (Result<Option<&'static str>, Held<&'static str>>, bool);

/// [`around`] on `fake` with a power action that fails when `power_fails`, while `still` holds; the
/// answer and whether the power action ran.
fn run(fake: &Fake, updates: Updates, still: &dyn Fn() -> bool, power_fails: bool) -> Ran {
    run_on(fake, updates, still, || power_fails.then_some("refused"))
}

fn run_on(
    fake: &Fake,
    updates: Updates,
    still: &dyn Fn() -> bool,
    power: impl FnOnce() -> Option<&'static str>,
) -> Ran {
    let ran = Cell::new(false);
    let answer = around(fake, updates, true, still, || {
        ran.set(true);
        power()
    });
    (answer, ran.get())
}

#[test]
fn install_triggers_just_before_the_power_action_and_takes_it_back_when_that_fails() {
    let fake = Fake::new(false, Ok(()));
    assert_eq!(run(&fake, Updates::Install, &|| true, false), (Ok(None), true));
    assert_eq!(fake.calls(), ["status", "reboot"]);
    let fake = Fake::new(false, Ok(()));
    let failed = run(&fake, Updates::Install, &|| true, true);
    assert_eq!(failed, (Ok(Some("refused")), true));
    assert_eq!(fake.calls(), ["status", "reboot", "down", "cancel"]);
}

#[test]
fn install_over_a_trigger_made_elsewhere_neither_triggers_again_nor_takes_it_back() {
    let fake = Fake::new(true, Ok(()));
    let failed = run(&fake, Updates::Install, &|| true, true);
    assert_eq!(failed, (Ok(Some("refused")), true));
    assert_eq!(fake.calls(), ["status"], "its action stays as it was set");
}

#[test]
fn install_with_nothing_prepared_any_more_runs_a_plain_power_action() {
    let stale = Some(Status::default());
    let fake = Fake::with(stale, Err(Some("Prepared update not found".into())), Ok(()));
    assert_eq!(run(&fake, Updates::Install, &|| true, false), (Ok(None), true));
    assert_eq!(fake.calls(), ["status"]);
}

#[test]
fn a_status_that_does_not_come_counts_a_trigger_as_another_programs() {
    let fake = Fake::with(None, Ok(()), Ok(()));
    let failed = run(&fake, Updates::Install, &|| true, true);
    assert_eq!(failed, (Ok(Some("refused")), true));
    assert_eq!(fake.calls(), ["status", "reboot"], "not taken back");
    let fake = Fake::with(None, Ok(()), Ok(()));
    assert_eq!(run(&fake, Updates::Skip, &|| true, false), (Ok(None), true));
    assert_eq!(fake.calls(), ["status", "cancel"], "an untick still cancels");
}

#[test]
fn a_trigger_that_will_not_come_back_after_a_failed_action_is_told() {
    let ready = Some(Status { prepared: true, triggered: false });
    let fake = Fake::with(ready, Ok(()), Err(Some("Not allowed.".into())));
    let failed = run(&fake, Updates::Install, &|| true, true);
    assert_eq!(failed, (Err(Held::Stays("refused")), true));
    assert_eq!(fake.calls(), ["status", "reboot", "down", "cancel"]);
}

#[test]
fn a_trigger_goes_with_an_attempt_given_up_on_unless_its_action_had_begun() {
    // `still` holds for the first `asks`.
    let given_up_after = |asks: usize| {
        let fake = Fake::new(false, Ok(()));
        let asked = Cell::new(0);
        let still = || asked.replace(asked.get() + 1) < asks;
        (run(&fake, Updates::Install, &still, true), fake.calls())
    };
    let dismissed = (Err(Held::Dismissed), false);
    let calls = |c: &[&str]| c.iter().map(|c| c.to_string()).collect::<Vec<_>>();
    assert_eq!(given_up_after(0), (dismissed.clone(), calls(&["status"])));
    assert_eq!(
        given_up_after(1),
        (dismissed, calls(&["status", "reboot", "down", "cancel"])),
        "during Trigger"
    );
    assert_eq!(
        given_up_after(2),
        ((Err(Held::Stays("refused")), true), calls(&["status", "reboot"])),
        "a newer attempt may count on it"
    );
}

#[test]
fn a_power_command_the_shutdown_kills_keeps_its_trigger() {
    let fake = Fake::new(false, Ok(()));
    let killed = || {
        fake.down.store(true, Ordering::SeqCst);
        Some("signal 15")
    };
    let failed = run_on(&fake, Updates::Install, &|| true, killed);
    assert_eq!(failed, (Err(Held::Stays("signal 15")), true));
    assert_eq!(fake.calls(), ["status", "reboot", "down"]);
}

#[test]
fn a_trigger_that_does_not_go_through_runs_no_power_action() {
    let refused = Fake::new(false, Err(Some("Not allowed.".into())));
    let failed = run(&refused, Updates::Install, &|| true, false);
    assert_eq!(failed, (Err(Held::NotSet("Not allowed.".into())), false));
    let dismissed = Fake::new(false, Err(None));
    let failed = run(&dismissed, Updates::Install, &|| true, false);
    assert_eq!(failed, (Err(Held::Dismissed), false));
}

#[test]
fn skip_takes_back_only_a_trigger_made_elsewhere_and_one_that_stays_holds_the_action() {
    let fake = Fake::new(true, Ok(()));
    assert_eq!(run(&fake, Updates::Skip, &|| true, false), (Ok(None), true));
    assert_eq!(fake.calls(), ["status", "cancel"]);
    let fake = Fake::new(false, Ok(()));
    assert_eq!(run(&fake, Updates::Skip, &|| true, false), (Ok(None), true));
    assert_eq!(fake.calls(), ["status"]);
    let fake = Fake::new(true, Err(Some("Not allowed.".into())));
    let held = run(&fake, Updates::Skip, &|| true, false);
    assert_eq!(held, (Err(Held::StillSet), false));
}

#[test]
fn leave_asks_packagekit_nothing() {
    let fake = Fake::new(true, Ok(()));
    assert!(run(&fake, Updates::Leave, &|| true, true).1);
    assert!(fake.calls().is_empty());
}

/// A harness on `fake` whose jobs run on threads, so their answers land later as they do live.
fn harness(fake: &Arc<Fake>) -> Harness {
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    crate::fsjobs::setup(&mut h.state);
    h.state.offline = Offline::on(fake.clone());
    h
}

fn panel_updates(h: &Harness) -> Option<UpdatesBox> {
    match &h.state.dialogs.views.last()?.dialog.style {
        Style::Welcome(w) => w.panel.updates,
        _ => None,
    }
}

#[test]
fn a_late_box_shows_whether_the_update_is_set_and_the_next_panel_comes_up_ticked() {
    for triggered in [false, true] {
        let fake = Fake::new(triggered, Ok(()));
        let mut h = harness(&fake);
        crate::power::run_action(&mut h.state, crate::config::PowerAction::Ask, Origin::Desktop);
        assert_eq!(panel_updates(&h), None, "nothing known yet");
        h.until("the answer", |s| s.offline.known.prepared);
        assert_eq!(panel_updates(&h).map(|b| b.checked), Some(triggered), "late");
        h.state.close_dialog_at(0);
        h.state.blue_turn_off();
        let next = panel_updates(&h).map(|b| b.checked);
        assert_eq!(next, Some(true), "from its first frame");
        assert_eq!(fake.calls(), ["status"], "a fresh answer is not asked again");
    }
}

#[test]
fn a_start_panel_row_without_updates_takes_back_one_that_is_set_to_install() {
    use crate::startmenu::StartRow;
    for row in [StartRow::ShutDown, StartRow::Restart] {
        let fake = Fake::new(true, Ok(()));
        let mut h = harness(&fake);
        let power = &mut h.state.config.power;
        (power.poweroff, power.reboot) = ("true".into(), "true".into());
        h.state.offline.known.prepared = true;
        h.state.start_row(row);
        answered(&mut h);
        assert_eq!(fake.calls(), ["status", "cancel"]);
    }
}

#[test]
fn nothing_prepared_leaves_the_panel_and_the_log_off_panel_alone() {
    struct Nothing;
    impl Bus for Nothing {
        fn status(&self) -> Option<Status> {
            Some(Status::default())
        }
        fn trigger(&self, _: After, _: bool) -> Answer {
            Ok(())
        }
        fn cancel(&self, _: bool) -> Answer {
            Ok(())
        }
        fn shutting_down(&self) -> bool {
            false
        }
    }
    let mut h = Harness::new();
    h.output("TEST-1", 1024, 768);
    crate::fsjobs::setup(&mut h.state);
    h.state.offline = Offline::on(Arc::new(Nothing));
    h.state.offline.known.prepared = true;
    h.state.blue_turn_off();
    h.until("the answer", |s| !s.offline.known.prepared);
    assert_eq!(panel_updates(&h), None);
    h.state.close_dialog_at(0);
    h.state.offline.known.prepared = true;
    h.state.run_action(&crate::config::Action::LogOff, 0);
    assert_eq!(panel_updates(&h), None);
}

fn answered(h: &mut Harness) {
    h.until("the attempt", |s| s.powering.busy());
    h.until("its answer", |s| !s.powering.busy());
    crate::crash::not_ending();
}

#[test]
fn a_turn_off_that_installs_triggers_at_its_power_action_and_runs_the_poweroff_command() {
    let fake = Fake::new(false, Ok(()));
    let mut h = harness(&fake);
    let install = Updates::Install;
    crate::sessionend::begin_updates(&mut h.state, Goal::TurnOff, "false".into(), install);
    answered(&mut h);
    assert_eq!(fake.calls(), ["status", "reboot", "down", "cancel"]);
    let d = &h.state.dialogs.views.last().unwrap().dialog;
    assert_eq!(d.title, "Turn Off Computer", "the poweroff command's refusal");
}

#[test]
fn a_turn_off_that_turns_nothing_off_says_when_the_update_stays_set() {
    for stays in [true, false] {
        let mut h = harness(&Fake::new(stays, Ok(())));
        let install = Updates::Install;
        crate::sessionend::begin_updates(&mut h.state, Goal::TurnOff, "true".into(), install);
        answered(&mut h);
        crate::harness::clock::advance(Duration::from_secs(120));
        h.until("the box", |s| {
            (s.dialogs.views.last()).is_some_and(|v| v.dialog.text.contains("2 minutes"))
        });
        let text = &h.state.dialogs.views.last().unwrap().dialog.text;
        assert_eq!(text.contains("Updates will install"), stays, "{text}");
    }
}

#[test]
fn a_power_key_turn_off_leaves_a_trigger_made_elsewhere() {
    let fake = Fake::new(true, Ok(()));
    let mut h = harness(&fake);
    h.state.config.power.poweroff = "true".into();
    crate::power::run_action(&mut h.state, crate::config::PowerAction::TurnOff, Origin::Desktop);
    answered(&mut h);
    assert!(fake.calls().is_empty());
}

#[test]
fn an_unticked_trigger_that_will_not_cancel_refuses_the_turn_off() {
    let fake = Fake::new(true, Err(Some("Not allowed.".into())));
    let mut h = harness(&fake);
    let skip = Updates::Skip;
    crate::sessionend::begin_updates(&mut h.state, Goal::TurnOff, "true".into(), skip);
    answered(&mut h);
    assert_eq!(fake.calls(), ["status", "cancel"]);
    let d = &h.state.dialogs.views.last().unwrap().dialog;
    assert_eq!(
        d.text,
        "Reprise could not turn off the computer.\n\nUpdates will install the next time the \
         computer starts, and Reprise could not change that."
    );
}

#[test]
fn a_turn_off_whose_prepared_update_went_stale_powers_off_plainly() {
    let stale = Some(Status::default());
    let fake = Fake::with(stale, Err(Some("Prepared update not found".into())), Ok(()));
    let mut h = harness(&fake);
    let install = Updates::Install;
    crate::sessionend::begin_updates(&mut h.state, Goal::TurnOff, "true".into(), install);
    answered(&mut h);
    assert_eq!(fake.calls(), ["status"]);
    assert!(h.state.dialogs.views.is_empty());
}

#[test]
fn a_session_end_that_gives_up_the_power_action_withdraws_its_prompts_and_runs_no_action() {
    /// Cancel waits, as on a password prompt, until the prompts are withdrawn.
    struct Prompts(Mutex<Option<bool>>, std::sync::Condvar);
    impl Bus for Prompts {
        fn status(&self) -> Option<Status> {
            None
        }
        fn trigger(&self, _: After, _: bool) -> Answer {
            Ok(())
        }
        fn cancel(&self, _: bool) -> Answer {
            let limit = Duration::from_secs(10);
            let withdrawn = self.0.lock().unwrap();
            drop(self.1.wait_timeout_while(withdrawn, limit, |w| w.is_none()).unwrap());
            Ok(())
        }
        fn shutting_down(&self) -> bool {
            false
        }
        fn withdraw(&self, ending: bool) {
            *self.0.lock().unwrap() = Some(ending);
            self.1.notify_all();
        }
    }
    type End = fn(&mut State);
    let log_off: End = |s| crate::sessionend::begin(s, Goal::LogOff, None, Origin::Desktop);
    let critical: End = |s| crate::sessionend::begin_critical(s, crate::sessionend::Act::TurnOff);
    // Whether a prompt on its way goes too.
    let ends: [(&str, Option<End>, bool); 4] = [
        ("none", None, true),
        ("quit", Some(crate::sessionend::quit), true),
        ("log-off", Some(log_off), true),
        ("critical", Some(critical), false),
    ];
    for (how, end, ending) in ends {
        let bus = Arc::new(Prompts(Mutex::default(), Default::default()));
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        crate::fsjobs::setup(&mut h.state);
        h.state.offline = Offline::on(bus.clone());
        h.state.config.power.poweroff = "false".into();
        let ran =
            std::env::temp_dir().join(format!("reprise-given-up-{}-{how}", std::process::id()));
        let _ = std::fs::remove_file(&ran);
        let cmd = format!("touch '{}'", ran.display());
        crate::sessionend::begin_updates(&mut h.state, Goal::TurnOff, cmd, Updates::Skip);
        h.until("the attempt", |s| s.powering.busy());
        match end {
            Some(end) => end(&mut h.state),
            None => bus.withdraw(true),
        }
        h.until("the withdrawal", |_| bus.0.lock().unwrap().is_some());
        assert_eq!(*bus.0.lock().unwrap(), Some(ending), "{how}");
        h.until("the attempt's thread", |_| Arc::strong_count(&bus) == 2);
        assert_eq!(ran.exists(), end.is_none(), "{how}: whether the command ran");
        crate::crash::not_ending();
    }
}
