use super::*;

#[test]
fn a_tls_login_checks_the_group_then_pam_then_starts_a_background_session() {
    let mut run = remote_run(enabled());
    assert_eq!(run.on(tls(7, "anna", "pw")), looked_up(7, "anna"));
    assert_eq!(run.on(member(7, ANNA)), remote_spawn(2, Mode::Remote, "anna", 1));
    assert_eq!(run.worker(2, secret("Password: ")), [to_worker(2, password("pw"))]);
    let mut want = vec![front(FrontEvent::Verified { conn: 7 })];
    want.extend(background_start(2, 7));
    assert_eq!(run.worker(2, authed("anna", ANNA)), want);
    assert_eq!(
        run.worker(2, started("c2", ANNA)),
        [Effect::OpenIntake { uid: ANNA }, Effect::Inhibit(Inhibit::Idle)]
    );
    assert_eq!(
        run.d.sessions.by_uid(ANNA),
        Some(&SessionEntry {
            id: "c2".into(),
            user: "anna".into(),
            uid: ANNA,
            vt: 7,
            started: Some(run.now),
            background: true,
            interface: None,
            num_lock: false,
            outputs: Vec::new(),
        })
    );
    assert_eq!(run.on(Input::IntakeOpen { uid: ANNA }), [front(FrontEvent::Accepted { conn: 7 })]);
    assert_eq!(run.on(ready(7, "anna")), [Effect::Forward { conn: 7, uid: ANNA }]);
    assert_eq!(run.on(Input::Forwarded { conn: 7, ok: true }), []);
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), []);
    assert_eq!(run.after(HANDOVER_DEADLINE).fire(Timer::Handover(7)), []);
}

#[test]
fn only_a_remote_start_runs_its_session_in_the_background() {
    let background = |effects: &[Effect]| {
        effects.iter().find_map(|e| match e {
            Effect::ToWorker { msg: ToWorker::Start { background, .. }, .. } => Some(*background),
            _ => None,
        })
    };
    let mut run = remote_run(enabled());
    assert_eq!(run.greeter(create("bert")), spawn(2, Mode::Login, "bert"));
    run.worker(2, authed("bert", BERT));
    let console = run.greeter(GreeterRequest::StartSession);
    assert_eq!(background(&console), Some(false), "{console:?}");
    let remote = run.verify(7, 3, "anna", ANNA);
    assert_eq!(background(&remote), Some(true), "{remote:?}");
}

#[test]
fn a_background_start_never_picks_the_vt_on_screen() {
    let mut run = remote_run(enabled());
    run.world.active_vt = 7;
    run.on(tls(7, "anna", "pw"));
    run.on(member(7, ANNA));
    run.worker(2, secret("Password: "));
    let mut want = vec![front(FrontEvent::Verified { conn: 7 })];
    want.extend(background_start(2, 8));
    assert_eq!(run.worker(2, authed("anna", ANNA)), want);
}

#[test]
fn a_second_prompt_from_pam_fails_the_remote_login() {
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "pw"));
    run.on(member(7, ANNA));
    run.worker(2, secret("Password: "));
    let effects = run.worker(2, secret("New password: "));
    assert_eq!(effects, [Effect::Kill(WorkerId(2))]);
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), denied(7, 0));
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "pw"));
    run.on(member(7, ANNA));
    let visible = FromWorker::Prompt { kind: AuthKind::Visible, text: "login: ".into() };
    assert_eq!(run.worker(2, visible), [Effect::Kill(WorkerId(2))]);
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), denied(7, 0));
}

fn authed_expired(user: &str, uid: u32) -> FromWorker {
    FromWorker::Authenticated { user: user.into(), uid, expired: true }
}

#[test]
fn an_expired_password_reconnects_to_the_running_session() {
    let mut run = anna_recovered(enabled(), "g1", Mode::Login.service());
    run.on(tls(7, "anna", "pw"));
    run.on(member(7, ANNA));
    run.worker(1, secret("Password: "));
    assert_eq!(
        run.worker(1, authed_expired("anna", ANNA)),
        [
            front(FrontEvent::Verified { conn: 7 }),
            to_worker(1, ToWorker::Cancel),
            Effect::OpenIntake { uid: ANNA },
        ]
    );
}

#[test]
fn an_expired_password_starts_no_session_and_counts_as_a_failure() {
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "pw"));
    run.on(member(7, ANNA));
    run.worker(2, secret("Password: "));
    let effects = run.worker(2, authed_expired("anna", ANNA));
    assert_eq!(effects, [Effect::Kill(WorkerId(2))]);
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), denied(7, 0));
    for conn in 8..=10 {
        let w = conn as u32 - 5;
        run.on(tls(conn, "anna", "pw"));
        run.on(member(conn, ANNA));
        run.worker(w, secret("Password: "));
        run.worker(w, authed_expired("anna", ANNA));
    }
    assert_eq!(
        run.on(tls(11, "anna", "pw")),
        armed(11),
        "the fifth login after four refusals is refused without a look-up"
    );
}

#[test]
fn a_login_for_a_user_with_a_session_hands_over_to_it_on_screen_or_not() {
    for seat_active in ["c1", "g1"] {
        let mut run = anna_recovered(enabled(), seat_active, Mode::Login.service());
        assert_eq!(
            run.verify(7, 1, "anna", ANNA),
            [
                front(FrontEvent::Verified { conn: 7 }),
                to_worker(1, ToWorker::Cancel),
                Effect::OpenIntake { uid: ANNA },
            ],
            "{seat_active} on screen"
        );
        assert_eq!(
            run.on(Input::IntakeOpen { uid: ANNA }),
            [front(FrontEvent::Accepted { conn: 7 })]
        );
        assert_eq!(run.on(ready(7, "anna")), [Effect::Forward { conn: 7, uid: ANNA }]);
    }
}

#[test]
fn a_remote_login_takes_in_a_live_session_the_table_lacks_and_stops_a_closing_one() {
    let mut run = remote_run(enabled());
    let c9 = logind("c9", "anna", ANNA, 7, "user", Mode::Login.service());
    run.world.login_sessions = vec![closing(c9.clone())];
    let effects = run.verify(7, 2, "anna", ANNA);
    assert_eq!(effects[1], Effect::StopSession("c9".into()));
    assert_eq!(effects[2..], background_start(2, 7));

    let mut run = remote_run(enabled());
    run.world.login_sessions = vec![c9];
    assert_eq!(
        run.verify(7, 2, "anna", ANNA),
        [
            front(FrontEvent::Verified { conn: 7 }),
            Effect::FollowLeader("c9".into()),
            to_worker(2, ToWorker::Cancel),
            Effect::OpenIntake { uid: ANNA },
        ]
    );
}

#[test]
fn a_remote_login_leaves_a_session_the_login_screen_is_starting_to_it() {
    let mut run = remote_run(enabled());
    run.greeter(create("anna"));
    run.worker(2, authed("anna", ANNA));
    run.greeter(GreeterRequest::StartSession);
    run.world.login_sessions = vec![logind("c2", "anna", ANNA, 7, "user", Mode::Login.service())];
    let mut want = vec![front(FrontEvent::Verified { conn: 7 })];
    want.extend(background_start(3, 8));
    assert_eq!(run.verify(7, 3, "anna", ANNA), want);
}

#[test]
fn two_logins_for_one_user_while_their_session_starts_share_it() {
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "pw"));
    run.on(tls_from(8, 2, "anna", "pw"));
    run.on(member(7, ANNA));
    assert_eq!(run.on(member(8, ANNA)), remote_spawn(3, Mode::Remote, "anna", 2));
    run.worker(2, secret("Password: "));
    run.worker(3, secret("Password: "));
    let mut want = vec![front(FrontEvent::Verified { conn: 7 })];
    want.extend(background_start(2, 7));
    assert_eq!(run.worker(2, authed("anna", ANNA)), want);
    assert_eq!(
        run.worker(3, authed("anna", ANNA)),
        [front(FrontEvent::Verified { conn: 8 }), to_worker(3, ToWorker::Cancel)],
        "the second login waits for the first one's start"
    );
    assert_eq!(
        run.worker(2, started("c2", ANNA)),
        [Effect::OpenIntake { uid: ANNA }, Effect::Inhibit(Inhibit::Idle)]
    );
    assert_eq!(
        run.on(Input::IntakeOpen { uid: ANNA }),
        [front(FrontEvent::Accepted { conn: 7 }), front(FrontEvent::Accepted { conn: 8 })]
    );
    assert_eq!(run.on(ready_from(8, 2, "anna")), [Effect::Forward { conn: 8, uid: ANNA }]);
    assert_eq!(run.on(ready(7, "anna")), [Effect::Forward { conn: 7, uid: ANNA }]);
}

#[test]
fn every_refusal_waits_the_refuse_delay() {
    let not_member = Input::Member {
        key: LookUpKey::Conn(7),
        found: Looked::Account { uid: ANNA, member: false },
    };
    let unknown = Input::Member { key: LookUpKey::Conn(7), found: Looked::Missing };
    let root =
        Input::Member { key: LookUpKey::Conn(7), found: Looked::Account { uid: 0, member: true } };
    let failed_look_up = Input::Member { key: LookUpKey::Conn(7), found: Looked::Failed };
    for answer in [not_member, unknown, root, failed_look_up] {
        let mut run = remote_run(enabled());
        assert_eq!(run.on(tls(7, "anna", "pw")), looked_up(7, "anna"));
        assert_eq!(run.on(answer), []);
        assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), denied(7, 0));
    }
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "wrong"));
    run.on(member(7, ANNA));
    run.worker(2, secret("Password: "));
    run.after(Duration::from_secs(1));
    let refused = run.worker(2, failed(ErrorKind::Auth, AUTH_FAILED));
    assert_eq!(refused, []);
    assert_eq!(
        run.after(REFUSE_DELAY - Duration::from_secs(1)).fire(Timer::Refuse(7)),
        denied(7, 0)
    );
}

#[test]
fn a_refusal_decided_after_the_refuse_delay_goes_out_at_once() {
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "wrong"));
    run.on(member(7, ANNA));
    run.worker(2, secret("Password: "));
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), []);
    let effects = run.after(Duration::from_secs(1)).worker(2, failed(ErrorKind::Auth, AUTH_FAILED));
    assert_eq!(effects, denied(7, 0));
}

#[test]
fn refused_logins_back_off_their_address_and_pause_every_other_unless_the_look_up_failed() {
    for (found, pauses) in [
        (Looked::Account { uid: ANNA, member: false }, true),
        (Looked::Missing, true),
        (Looked::Failed, false),
    ] {
        let mut run = remote_run(enabled());
        for conn in 1..=4 {
            assert_eq!(run.on(tls(conn, "anna", "pw")), looked_up(conn, "anna"));
            run.on(Input::Member { key: LookUpKey::Conn(conn), found });
        }
        assert_eq!(run.on(tls(5, "anna", "pw")), armed(5), "{found:?}: no look-up, it must wait");
        assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(5)), denied(5, 2), "{found:?}");

        let mut run = remote_run(enabled());
        for n in 1..=PAUSE_AFTER as u8 {
            let conn = u64::from(n);
            assert_eq!(run.on(tls_from(conn, n, "anna", "pw")), looked_up(conn, "anna"));
            run.on(Input::Member { key: LookUpKey::Conn(conn), found });
            run.after(Duration::from_secs(30));
        }
        for conn in 11..=14 {
            let want = if pauses { armed(conn) } else { looked_up(conn, "anna") };
            let effects = run.on(tls_from(conn, 11, "anna", "pw"));
            assert_eq!(effects, want, "{found:?}: an address that never failed");
            run.on(Input::Member { key: LookUpKey::Conn(conn), found });
        }
        run.after(REFUSE_DELAY);
        for (conn, backoff_s) in [(11, 0), (12, 0), (13, 0), (14, 2)] {
            let heard = run.fire(Timer::Refuse(conn));
            assert_eq!(heard, denied(conn, backoff_s), "{found:?}: the pause does not show");
        }
        run.after(PAUSE - Duration::from_secs(30));
        let effects = run.on(tls_from(15, 15, "anna", "pw"));
        assert_eq!(effects, looked_up(15, "anna"), "{found:?}: tries in a pause add nothing to it");
    }
}

#[test]
fn tls_and_nla_logins_back_off_and_pause_each_on_their_own_failures() {
    let not_member = |conn| Input::Member {
        key: LookUpKey::Conn(conn),
        found: Looked::Account { uid: ANNA, member: false },
    };
    type Login = fn(u64, u8, &str, &str) -> Input;
    let kinds: [(&str, Login, Login); 2] =
        [("TLS", tls_from, nla_from), ("NLA", nla_from, tls_from)];
    for (kind, failing, other) in kinds {
        let mut run = remote_run(enabled());
        for conn in 1..=4 {
            assert_eq!(run.on(failing(conn, 1, "anna", "pw")), looked_up(conn, "anna"));
            run.on(not_member(conn));
        }
        assert_eq!(
            run.on(failing(5, 1, "anna", "pw")),
            armed(5),
            "{kind} failures back the address off for {kind}"
        );
        assert_eq!(
            run.on(other(6, 1, "anna", "pw")),
            looked_up(6, "anna"),
            "{kind} failures leave the address's other kind of login alone"
        );

        let mut run = remote_run(enabled());
        for n in 1..=PAUSE_AFTER as u8 {
            let conn = u64::from(n);
            assert_eq!(run.on(failing(conn, n, "anna", "pw")), looked_up(conn, "anna"));
            run.on(not_member(conn));
            run.after(Duration::from_secs(30));
        }
        assert_eq!(
            run.on(failing(11, 11, "anna", "pw")),
            armed(11),
            "{kind} failures pause {kind}"
        );
        assert_eq!(
            run.on(other(12, 12, "anna", "pw")),
            looked_up(12, "anna"),
            "a {kind} pause leaves the other kind of login alone"
        );
    }
}

#[test]
fn max_sessions_refuses_a_new_session_but_not_an_existing_one() {
    let remote = MachineRemote { max_sessions: 1, ..enabled() };
    let mut run = anna_recovered(remote, "c1", Mode::Login.service());
    let effects = run.verify(7, 1, "carl", CARL);
    assert_eq!(effects, [front(FrontEvent::Verified { conn: 7 }), to_worker(1, ToWorker::Cancel)]);
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), [denied_verified(7)]);
    assert_eq!(
        run.verify(8, 2, "anna", ANNA),
        [
            front(FrontEvent::Verified { conn: 8 }),
            to_worker(2, ToWorker::Cancel),
            Effect::OpenIntake { uid: ANNA },
        ]
    );
}

#[test]
fn a_hand_over_not_taken_by_the_deadline_is_denied_and_the_session_kept() {
    let mut run = remote_run(enabled());
    run.anna_in_background(7, 2);
    let effects = run.after(HANDOVER_DEADLINE).fire(Timer::Handover(7));
    assert_eq!(effects, [denied_verified(7), Effect::DropConn { conn: 7 },]);
    assert!(run.d.sessions.by_id("c2").is_some());
    assert_eq!(run.on(Input::IntakeOpen { uid: ANNA }), []);
    assert_eq!(run.on(ready(7, "anna")).last(), Some(&Effect::DropConn { conn: 7 }));
}

#[test]
fn a_login_whose_authenticate_comes_late_still_gets_the_whole_hand_over_deadline() {
    let mut run = remote_run(enabled());
    run.after(Duration::from_secs(20));
    assert_eq!(run.on(tls(7, "anna", "pw")), looked_up(7, "anna"));
    let early = HANDOVER_DEADLINE - Duration::from_millis(100);
    assert_eq!(run.after(early).fire(Timer::Handover(7)), []);
}

#[test]
fn nla_verifies_the_delegated_password_against_the_stored_hash() {
    let mut run = remote_run(enabled());
    assert_eq!(run.d.set_remote_passwords(vec![stored("anna", ANNA, "Remote1!")]), []);
    assert_eq!(run.on(nla(7, "anna", "Remote1!")), looked_up(7, "anna"));
    assert_eq!(
        run.on(member(7, ANNA)),
        remote_spawn(2, Mode::RemoteNla, "anna", 1),
        "a match spawns the account check, and no answer goes to it"
    );
    assert_eq!(run.on(nla(8, "anna", "remote1!")), looked_up(8, "anna"));
    assert_eq!(run.on(member(8, ANNA)), [], "a mismatch");
    assert_eq!(run.on(nla(9, "carl", "Remote1!")), looked_up(9, "carl"));
    assert_eq!(run.on(member(9, CARL)), [], "no stored hash");
    run.after(REFUSE_DELAY);
    assert_eq!(run.fire(Timer::Refuse(8)), denied(8, 0));
    assert_eq!(run.fire(Timer::Refuse(9)), denied(9, 0));
    let mut want = vec![front(FrontEvent::Verified { conn: 7 })];
    want.extend(background_start(2, 7));
    assert_eq!(run.worker(2, authed("anna", ANNA)), want);
}

#[test]
fn a_delegated_password_stored_under_another_name_for_the_uid_is_refused() {
    let mut run = remote_run(enabled());
    run.d.set_remote_passwords(vec![stored("alice", ANNA, "Remote1!")]);
    assert_eq!(run.on(nla(7, "anna", "Remote1!")), looked_up(7, "anna"));
    assert_eq!(run.on(member(7, ANNA)), []);
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), denied(7, 0));
}

#[test]
fn nla_into_a_running_session_runs_the_account_check_first() {
    let mut run = anna_recovered(enabled(), "c1", Mode::Login.service());
    run.d.set_remote_passwords(vec![stored("anna", ANNA, "Remote1!")]);
    run.on(nla(7, "anna", "Remote1!"));
    assert_eq!(run.on(member(7, ANNA)), remote_spawn(1, Mode::RemoteNla, "anna", 1));
    assert_eq!(
        run.worker(1, authed("anna", ANNA)),
        [
            front(FrontEvent::Verified { conn: 7 }),
            to_worker(1, ToWorker::Cancel),
            Effect::OpenIntake { uid: ANNA },
        ]
    );
    run.on(nla(8, "anna", "Remote1!"));
    run.on(member(8, ANNA));
    let expired = run.worker(2, failed(ErrorKind::Account, "the account has expired"));
    assert_eq!(expired, [], "a refused account is never verified");
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(8)), denied(8, 0));
}

#[test]
fn remote_logins_while_disabled_are_denied() {
    let mut run = remote_run(MachineRemote::default());
    assert_eq!(run.on(tls(7, "anna", "pw")), armed(7));
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), denied(7, 0));
}

#[test]
fn more_than_max_remote_checks_at_once_are_denied() {
    let mut run = remote_run(enabled());
    for conn in 1..=MAX_REMOTE_CHECKS as u64 {
        assert_eq!(run.on(tls_from(conn, conn as u8, "anna", "pw")), looked_up(conn, "anna"));
    }
    for conn in 9..=12 {
        assert_eq!(run.on(tls_from(conn, 9, "anna", "pw")), armed(conn));
    }
    run.after(REFUSE_DELAY);
    for (conn, backoff_s) in [(9, 0), (10, 0), (11, 0), (12, 2)] {
        assert_eq!(run.fire(Timer::Refuse(conn)), denied(conn, backoff_s), "as after any refusal");
    }
    run.on(member(1, ANNA));
    run.worker(2, secret("Password: "));
    run.worker(2, authed("anna", ANNA));
    assert_eq!(
        run.on(tls_from(10, 10, "anna", "pw")),
        looked_up(10, "anna"),
        "a verified login is no longer a check"
    );
}

#[test]
fn a_front_holding_max_logins_is_not_heard_until_one_ends() {
    let mut run = remote_run(enabled());
    for conn in 0..MAX_LOGINS as u64 {
        run.on(tls_from(conn, conn as u8, "Not A Name", "pw"));
    }
    assert_eq!(run.on(tls_from(900, 1, "anna", "pw")), vec![]);
    run.after(REFUSE_DELAY).fire(Timer::Refuse(0));
    assert_eq!(run.on(tls_from(901, 1, "anna", "pw")), armed(901));
}

#[test]
fn a_login_the_front_gave_up_holds_its_place_until_its_hand_over_deadline() {
    let mut run = remote_run(enabled());
    for conn in 0..MAX_LOGINS as u64 {
        run.on(tls_from(conn, 1, "anna", "pw"));
        run.gone(conn);
    }
    assert_eq!(
        run.on(tls_from(900, 1, "anna", "pw")),
        [],
        "the logins the front gave up still count, and so do their timers"
    );
    run.after(REFUSE_DELAY);
    for conn in 0..MAX_LOGINS as u64 {
        assert_eq!(run.fire(Timer::Refuse(conn)), []);
    }
    run.after(HANDOVER_DEADLINE - REFUSE_DELAY);
    for conn in 0..MAX_LOGINS as u64 {
        assert_eq!(run.fire(Timer::Handover(conn)), []);
    }
    assert_eq!(run.on(tls_from(901, 1, "anna", "pw")), looked_up(901, "anna"));
}

#[test]
fn a_login_given_up_during_its_look_up_counts_among_the_checks_until_it_answers() {
    let mut run = remote_run(enabled());
    let looks_up =
        |effects: &[Effect]| (effects.iter()).any(|e| matches!(e, Effect::LookUp { .. }));
    for conn in 1..=MAX_REMOTE_CHECKS as u8 {
        assert!(looks_up(&run.on(tls_from(conn.into(), conn, "anna", "pw"))));
        run.gone(conn.into());
    }
    assert!(
        !looks_up(&run.on(tls_from(10, 10, "anna", "pw"))),
        "the look-ups of the logins given up still run"
    );
    run.on(member(1, ANNA));
    assert!(looks_up(&run.on(tls_from(11, 11, "anna", "pw"))));
}

#[test]
fn a_second_login_for_a_conn_still_held_changes_nothing() {
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "pw"));
    assert_eq!(run.on(tls(7, "bert", "pw")), []);
    assert_eq!(run.on(member(7, ANNA)), remote_spawn(2, Mode::Remote, "anna", 1));
    run.on(Input::Front(FrontRequest::Gone { conn: 7 }));
    assert_eq!(run.on(tls(7, "bert", "pw")), [], "given up, it holds its place");
}

#[test]
fn an_earlier_logins_timers_leave_a_later_one_of_its_conn_alone() {
    let mut run = remote_run(enabled());
    run.anna_in_background(7, 2);
    run.on(Input::IntakeOpen { uid: ANNA });
    run.on(ready(7, "anna"));
    run.on(Input::Forwarded { conn: 7, ok: true });
    let second = run.after(Duration::from_secs(1)).on(tls(7, "Not A Name", "pw"));
    assert_eq!(second, armed(7));
    let secs = Duration::from_secs;
    assert_eq!(run.after(secs(2)).fire(Timer::Refuse(7)), [], "3 s after the first login");
    assert_eq!(run.after(secs(1)).fire(Timer::Refuse(7)), denied(7, 0));
    run.on(tls(7, "anna", "pw"));
    assert_eq!(run.after(secs(4)).fire(Timer::Handover(7)), [], "8 s after the first login");
    let denied = run.after(secs(4)).fire(Timer::Handover(7));
    assert!(denied.contains(&Effect::DropConn { conn: 7 }), "{denied:?}");
}

#[test]
fn wrong_logins_are_logged_with_their_address_but_not_each_and_never_with_what_was_typed() {
    const LOGINS: u64 = 40;
    // No other test in this process logs either.
    let (address, typed) = ("198.51.100.77", "typed4711");
    reprisebus::testbus::logged();
    let mut run = remote_run(enabled());
    for conn in 1..=LOGINS {
        let effects = run.on(Input::Front(FrontRequest::Authenticate {
            conn,
            peer: SocketAddr::new(address.parse().unwrap(), 50000),
            user: typed.into(),
            secret: Secret::Password(Zeroizing::new(typed.into())),
        }));
        if !effects.iter().any(|e| matches!(e, Effect::LookUp { .. })) {
            continue;
        }
        if conn == 1 {
            let key = LookUpKey::Conn(conn);
            run.on(Input::Member { key, found: Looked::Missing });
            continue;
        }
        let effects = run.on(member(conn, ANNA));
        let [Effect::Spawn { worker: WorkerId(w), .. }] = effects[..] else {
            panic!("a member's password is checked, got {effects:?}");
        };
        run.worker(w, secret("Password: "));
        run.worker(w, failed(ErrorKind::Auth, AUTH_FAILED));
    }
    let lines = reprisebus::testbus::logged();
    let refused = lines.iter().filter(|l| l.contains(address)).count() as u64;
    assert!((1..LOGINS).contains(&refused), "{refused} lines for {LOGINS} logins");
    let told: Vec<_> = lines.iter().filter(|l| l.contains(typed)).collect();
    assert!(told.is_empty(), "{told:?}");
}

#[test]
fn a_refusal_before_any_check_is_logged_once_a_minute() {
    let (mut log, now) = (remote::GateLog::default(), Instant::now());
    assert_eq!(log.take(now, "off"), Some(0));
    for n in 1..49 {
        assert_eq!(log.take(now + Duration::from_millis(100 * n), "off"), None);
    }
    assert_eq!(log.take(now + Duration::from_secs(5), "paused"), Some(0), "another reason");
    assert_eq!(log.take(now + remote::GATE_LOG_EVERY, "off"), Some(48), "counted meanwhile");
}

#[test]
fn a_ready_for_another_user_is_dropped() {
    let mut run = remote_run(enabled());
    run.anna_in_background(7, 2);
    run.on(Input::IntakeOpen { uid: ANNA });
    assert_eq!(run.on(ready(7, "bert")), [Effect::DropConn { conn: 7 }]);
    assert_eq!(run.on(ready(7, "anna")), [Effect::DropConn { conn: 7 }]);
}

#[test]
fn a_ready_for_a_conn_never_accepted_is_dropped() {
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "pw"));
    assert_eq!(run.on(ready(7, "anna")), [Effect::DropConn { conn: 7 }]);
    assert_eq!(run.on(member(7, ANNA)), [], "the login is forgotten");
    assert_eq!(run.on(ready(9, "anna")), [Effect::DropConn { conn: 9 }]);
}

#[test]
fn a_user_name_no_account_can_have_is_refused_without_a_look_up() {
    let long = "a".repeat(33);
    for (conn, name) in [(1, "Anna"), (2, "1anna"), (3, "an na"), (4, ""), (5, long.as_str())] {
        let mut run = remote_run(enabled());
        assert_eq!(run.on(tls(conn, name, "pw")), armed(conn), "{name:?}");
        assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(conn)), denied(conn, 0));
    }
    let mut run = remote_run(enabled());
    let name = format!("_{}", "a.b-c_9".repeat(5))[..32].to_string();
    assert_eq!(run.on(tls(1, &name, "pw")), looked_up(1, &name));
}

#[test]
fn a_lost_front_kills_unstarted_checks_and_forgets_its_conns() {
    let mut run = remote_run(enabled());
    run.on(Input::FrontLinked);
    let mut want = vec![front(FrontEvent::Verified { conn: 7 })];
    want.extend(background_start(2, 7));
    assert_eq!(run.verify(7, 2, "anna", ANNA), want);
    run.on(tls_from(8, 2, "bert", "pw"));
    run.on(member(8, BERT));
    run.on(tls_from(9, 3, "carl", "pw"));
    assert_eq!(run.on(Input::FrontLost), [Effect::Kill(WorkerId(3))]);
    assert_eq!(
        run.worker(2, started("c2", ANNA)),
        [Effect::OpenIntake { uid: ANNA }, Effect::Inhibit(Inhibit::Idle)],
        "a start in flight goes on"
    );
    assert_eq!(run.on(Input::IntakeOpen { uid: ANNA }), []);
    assert_eq!(run.on(member(9, CARL)), []);
    run.after(HANDOVER_DEADLINE);
    for conn in [7, 8, 9] {
        assert_eq!(run.fire(Timer::Refuse(conn)), []);
        assert_eq!(run.fire(Timer::Handover(conn)), []);
    }
    run.on(Input::FrontLinked);
    assert_eq!(
        run.on(tls(7, "carl", "pw")),
        looked_up(7, "carl"),
        "a new front's conn 7 is a new login"
    );
}

#[test]
fn a_lost_front_and_a_gone_conn_drop_the_hand_overs_in_flight() {
    for given_up in [Input::FrontLost, Input::Front(FrontRequest::Gone { conn: 7 })] {
        let row = format!("{given_up:?}");
        let mut run = remote_run(enabled());
        run.anna_in_background(7, 2);
        run.on(Input::IntakeOpen { uid: ANNA });
        assert_eq!(run.on(ready(7, "anna")), [Effect::Forward { conn: 7, uid: ANNA }]);
        assert_eq!(run.on(given_up), [Effect::DropConn { conn: 7 }], "{row}");
        assert_eq!(run.on(Input::Forwarded { conn: 7, ok: true }), [], "{row}: a late result");
    }
}

#[test]
fn a_login_whose_user_has_the_most_hand_overs_untaken_is_denied_and_leaves_its_place() {
    let mut run = remote_run(enabled());
    run.anna_in_background(1, 2);
    run.on(Input::IntakeOpen { uid: ANNA });
    for conn in 2..=5 {
        run.verify(conn, conn as u32 + 1, "anna", ANNA);
    }
    for conn in 1..=4 {
        assert_eq!(run.on(ready(conn, "anna")), [Effect::Forward { conn, uid: ANNA }]);
    }
    let want = [denied_verified(5), Effect::DropConn { conn: 5 }];
    assert_eq!(run.on(ready(5, "anna")), want);
    assert_eq!(run.on(tls(5, "anna", "pw")), looked_up(5, "anna"), "conn 5 is free again");
}

#[test]
fn a_gone_conn_kills_its_worker() {
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "pw"));
    run.on(member(7, ANNA));
    assert_eq!(run.on(Input::Front(FrontRequest::Gone { conn: 7 })), [Effect::Kill(WorkerId(2))]);
    assert_eq!(run.worker(2, secret("Password: ")), []);
    assert_eq!(run.exited(2), []);
    run.after(HANDOVER_DEADLINE);
    assert_eq!(run.fire(Timer::Refuse(7)), []);
    assert_eq!(run.fire(Timer::Handover(7)), []);
}

#[test]
fn a_front_that_links_while_remote_logins_are_off_is_stopped() {
    let mut run = remote_run(MachineRemote::default());
    assert_eq!(run.on(Input::FrontLinked), []);
    assert_eq!(
        run.on(Input::Front(FrontRequest::Hello)),
        [Effect::Front(FrontUnit::Stop)],
        "the unit restarts with reprise-login whatever the settings say"
    );
}

#[test]
fn every_refusal_from_one_address_carries_the_back_off_of_its_authenticate() {
    let backoff = |wrong_password: bool| {
        let mut run = remote_run(enabled());
        for conn in 1..=3 {
            run.on(tls(conn, "anna", "pw"));
            run.on(Input::Member {
                key: LookUpKey::Conn(conn),
                found: Looked::Account { uid: ANNA, member: false },
            });
        }
        run.on(tls(4, "anna", "pw"));
        if wrong_password {
            run.on(member(4, ANNA));
            run.worker(2, secret("Password: "));
            run.after(Duration::from_millis(1500));
            run.worker(2, failed(ErrorKind::Auth, AUTH_FAILED));
            run.after(REFUSE_DELAY - Duration::from_millis(1500));
        } else {
            run.after(Duration::from_millis(50));
            run.on(Input::Member {
                key: LookUpKey::Conn(4),
                found: Looked::Account { uid: ANNA, member: false },
            });
            run.after(REFUSE_DELAY - Duration::from_millis(50));
        }
        match run.fire(Timer::Refuse(4)).as_slice() {
            [Effect::ToFront(FrontEvent::Denied { conn: 4, backoff_s, verified: false })] => {
                *backoff_s
            }
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(backoff(false), 2, "the fourth failure backs off 2 s");
    assert_eq!(backoff(true), 2, "a wrong password tells the same");
}

#[test]
fn pam_passing_a_tls_login_without_asking_its_password_refuses_it() {
    let mut run = remote_run(enabled());
    run.on(tls(7, "anna", "pw"));
    run.on(member(7, ANNA));
    assert_eq!(run.worker(2, authed("anna", ANNA)), [Effect::Kill(WorkerId(2))]);
    assert_eq!(run.after(REFUSE_DELAY).fire(Timer::Refuse(7)), denied(7, 0));
}

#[test]
fn a_forward_never_confirmed_expires_at_the_hand_over_deadline() {
    let mut run = remote_run(enabled());
    run.anna_in_background(7, 2);
    run.on(Input::IntakeOpen { uid: ANNA });
    assert_eq!(run.on(ready(7, "anna")), [Effect::Forward { conn: 7, uid: ANNA }]);
    let effects = run.after(HANDOVER_DEADLINE).fire(Timer::Handover(7));
    assert_eq!(effects, [Effect::DropConn { conn: 7 }]);
    assert_eq!(run.on(Input::Forwarded { conn: 7, ok: true }), []);
    assert_eq!(run.on(tls(7, "anna", "pw")), looked_up(7, "anna"), "conn 7 is free again");
}

#[test]
fn a_ready_whose_socket_is_connected_elsewhere_is_dropped() {
    let mut run = remote_run(enabled());
    run.anna_in_background(7, 2);
    run.on(Input::IntakeOpen { uid: ANNA });
    assert_eq!(run.on(ready_from(7, 9, "anna")), [Effect::DropConn { conn: 7 }]);
    let effects = run.on(ready(7, "anna"));
    assert_eq!(effects, [Effect::DropConn { conn: 7 }]);
}

#[test]
fn addresses_in_one_ipv6_64_back_off_together() {
    let from = |conn: u64, net: u16, host: u16| {
        let ip = std::net::Ipv6Addr::new(0x2001, 0xdb8, 0, net, 0, 0, 0, host);
        Input::Front(FrontRequest::Authenticate {
            conn,
            peer: SocketAddr::from((ip, 50000)),
            user: "anna".into(),
            secret: Secret::Password(Zeroizing::new("pw".into())),
        })
    };
    let no_account = |conn| Input::Member { key: LookUpKey::Conn(conn), found: Looked::Missing };
    let looks_up = |effects: &[Effect]| effects.iter().any(|e| matches!(e, Effect::LookUp { .. }));
    let mut run = remote_run(enabled());
    for conn in 1..=4 {
        assert!(looks_up(&run.on(from(conn, 0, conn as u16))));
        run.on(no_account(conn));
    }
    let effects = run.on(from(5, 0, 5));
    assert!(!looks_up(&effects), "the /64 backs off: {effects:?}");
    let effects = run.on(from(6, 1, 1));
    assert!(looks_up(&effects), "another /64 does not: {effects:?}");
}
