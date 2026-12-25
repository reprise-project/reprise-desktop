use super::*;

fn autologin_anna() -> MachineConfig {
    MachineConfig {
        login: repriselogin::machine::LoginConfig {
            autologin_user: Some("anna".into()),
            ..Default::default()
        },
        ..MachineConfig::default()
    }
}

#[test]
fn a_session_logind_did_not_describe_gets_the_login_screen_and_comes_back_at_its_users_login() {
    let mut run = Run::machine(autologin_anna());
    run.world.undescribed = true;
    assert_eq!(run.d.recover(vec![], Some("c1")), []);
    assert_eq!(run.start(), greeter_spawn(1), "no autologin beside it");

    let mut run = Run::machine(MachineConfig::default());
    let bert = logind("c3", "bert", BERT, 8, "user", Mode::Login.service());
    run.d.recover(vec![bert], Some("c1"));
    assert_eq!(run.start(), greeter_spawn(1), "with another's session in the table too");
    let c1 = logind("c1", "anna", ANNA, 7, "user", Mode::Login.service());
    run.world.login_sessions = vec![c1];
    run.greeter(create("anna"));
    run.worker(2, authed("anna", ANNA));
    let resumed = run.greeter(GreeterRequest::StartSession);
    assert!(resumed.contains(&Effect::UnlockSession("c1".into())), "{resumed:?}");
}

#[test]
fn recovery_marks_sessions_off_the_seat_background_and_links_only_them() {
    let mut run = Run::machine(config(enabled()));
    let found = vec![
        logind("c1", "anna", ANNA, 7, "user", "reprise-login-remote"),
        logind("c3", "bert", BERT, 8, "user", "reprise-login"),
        logind("c4", "carl", CARL, 9, "user", "reprise-login"),
    ];
    assert_eq!(
        run.d.recover(found, Some("c3")),
        [Effect::ReopenIntake { uid: ANNA }, Effect::Inhibit(Inhibit::Idle),]
    );
    let background = |id| run.d.sessions.by_id(id).map(|e| e.background);
    assert_eq!(background("c1"), Some(true));
    assert_eq!(background("c3"), Some(false));
    assert_eq!(
        background("c4"),
        Some(false),
        "a console session off the seat is no background one"
    );
}

#[test]
fn a_recovered_switched_away_console_session_holds_no_inhibitor_and_never_ends_unviewed() {
    let remote = MachineRemote { end_disconnected_after_min: Some(30), ..enabled() };
    let mut run = Run::machine(config(remote));
    let found = vec![logind("c1", "anna", ANNA, 7, "user", "reprise-login")];
    assert_eq!(run.d.recover(found, Some("g1")), []);
    assert_eq!(run.d.link_served(|_| true), [Effect::ReopenIntake { uid: ANNA }]);
    assert_eq!(run.viewers(ANNA, 1), [Effect::Inhibit(Inhibit::SleepAndIdle)]);
    assert_eq!(run.viewers(ANNA, 0), [Effect::Inhibit(Inhibit::Nothing)], "no Disconnected timer");
}

#[test]
fn with_remote_logins_off_recovery_links_only_background_sessions() {
    let mut run = Run::machine(config(MachineRemote::default()));
    let found = vec![
        logind("c1", "anna", ANNA, 7, "user", "reprise-login-remote-nla"),
        logind("c3", "bert", BERT, 8, "user", "reprise-login"),
    ];
    assert_eq!(
        run.d.recover(found, Some("g1")),
        [Effect::ReopenIntake { uid: ANNA }, Effect::Inhibit(Inhibit::Idle),]
    );
}

#[test]
fn a_restart_links_a_console_session_only_while_its_hand_over_server_runs() {
    for remote in [MachineRemote::default(), enabled()] {
        let mut run = Run::machine(config(remote));
        let found = vec![
            logind("c1", "anna", ANNA, 7, "user", Mode::Login.service()),
            logind("c3", "bert", BERT, 8, "user", Mode::Login.service()),
        ];
        assert_eq!(run.d.recover(found, Some("c1")), []);
        assert_eq!(run.d.link_served(|uid| uid == BERT), [Effect::ReopenIntake { uid: BERT }]);
        assert_eq!(run.on(Input::IntakeOpen { uid: BERT }), []);
        assert_eq!(
            run.viewers(BERT, 1),
            [Effect::Inhibit(Inhibit::SleepAndIdle)],
            "the client still connected keeps the computer awake"
        );
    }
}

#[test]
fn a_recovered_background_session_ends_once_its_server_reports_no_client_or_never_reports() {
    let remote = MachineRemote { end_disconnected_after_min: Some(30), ..MachineRemote::default() };
    let mut run = Run::machine(config(remote));
    let found = vec![logind("c1", "anna", ANNA, 7, "user", "reprise-login-remote")];
    run.d.recover(found, Some("g1"));
    assert_eq!(run.on(Input::IntakeOpen { uid: ANNA }), []);
    assert_eq!(
        run.viewers(ANNA, 1),
        [Effect::Inhibit(Inhibit::SleepAndIdle)],
        "a client still connected keeps it"
    );
    assert_eq!(
        run.after(Duration::from_secs(10)).viewers(ANNA, 0),
        [disconnect_arm("c1", 1, 30), Effect::Inhibit(Inhibit::Idle)]
    );

    let remote = MachineRemote { end_disconnected_after_min: Some(30), ..enabled() };
    let mut run = Run::machine(config(remote));
    let found = vec![logind("c1", "anna", ANNA, 7, "user", "reprise-login-remote")];
    run.d.recover(found, Some("g1"));
    let effects = run.on(Input::IntakeLost { uid: ANNA });
    assert_eq!(
        effects,
        [disconnect_arm("c1", 1, 30)],
        "a server that never reports counts as no client"
    );
}
