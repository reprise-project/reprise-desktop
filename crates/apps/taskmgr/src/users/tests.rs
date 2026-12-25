use super::*;

/// A session of user `user` (uid `uid`) on seat0's VT `vt`, opened by reprise-login.
pub(crate) fn session(id: &str, uid: u32, user: &str, vt: u32) -> Session {
    Session {
        id: id.into(),
        uid,
        user: user.into(),
        seat: "seat0".into(),
        vt,
        class: "user".into(),
        state: "online".into(),
        active: false,
        locked: true,
        remote: false,
        remote_host: String::new(),
        service: "reprise-login".into(),
        kind: "wayland".into(),
    }
}

pub(crate) fn sessions() -> Vec<Session> {
    vec![
        Session {
            active: true,
            locked: false,
            state: "active".into(),
            ..session("2", 1000, "user", 2)
        },
        session("5", 1001, "emma", 3),
        Session {
            seat: String::new(),
            vt: 0,
            active: true,
            locked: false,
            remote: true,
            remote_host: "laptop".into(),
            service: "sshd".into(),
            kind: "tty".into(),
            ..session("12", 1000, "user", 0)
        },
        Session { class: "greeter".into(), ..session("c1", 964, "reprise-greeter", 1) },
        Session { state: "closing".into(), ..session("4", 1002, "max", 4) },
    ]
}

pub(crate) fn full_name(uid: u32) -> Option<String> {
    match uid {
        1000 => Some("Sam User".into()),
        1001 => Some("Emma Kid".into()),
        _ => None,
    }
}

#[test]
fn the_page_lists_the_sessions_people_logged_on_with() {
    let rows = rows(sessions(), full_name, None, None);
    let cells: Vec<Vec<String>> = rows.iter().map(Row::cells).collect();
    assert_eq!(
        cells,
        [
            ["user", "Sam User", "2", "Active", "Console (VT 2)"],
            ["emma", "Emma Kid", "5", "Disconnected", "Console (VT 3)"],
            ["user", "Sam User", "12", "Active", "Remote from laptop"],
        ],
        "no login screen, no session closing after its log off"
    );
}

#[test]
fn a_session_s_status_and_client_follow_logind() {
    let row = |s: Session| Row { session: s, full_name: String::new(), viewer: None };
    let s = session("3", 1000, "u", 2);
    let locked_at_screen = Session { active: true, ..s.clone() };
    assert_eq!(row(locked_at_screen).status(), "locked");
    assert_eq!(row(s.clone()).status(), "disconnected", "behind another session, locked or not");
    let rdp = Session {
        remote: true,
        remote_host: "10.0.0.5".into(),
        service: "reprise-login-remote-nla".into(),
        vt: 0,
        ..s.clone()
    };
    assert_eq!(row(rdp.clone()).client(), "Remote Desktop from 10.0.0.5");
    let rdp = Session { remote_host: String::new(), ..rdp };
    assert_eq!(row(rdp).client(), "Remote Desktop");
    let no_vt = Session { vt: 0, ..s };
    assert_eq!(row(no_vt).client(), "Console");
}

#[test]
fn the_own_session_viewed_over_remote_desktop_reads_its_status_from_its_server() {
    let mut all = sessions();
    all.push(Session { locked: false, ..session("27", 1000, "user", 7) });
    let client = |address: &str| reprisebus::remote::Client {
        address: address.into(),
        user: "user".into(),
        since: 0,
    };
    let remote = reprisebus::remote::Status {
        clients: vec![client("[::ffff:192.0.2.7]:44296"), client("192.0.2.8:50000")],
        ..Default::default()
    };
    let mut locked = all.clone();
    let viewed = rows(all, full_name, Some("27"), Some(&remote));
    let cells: Vec<Vec<String>> = viewed.iter().map(Row::cells).collect();
    assert_eq!(
        cells,
        [
            ["user", "Sam User", "2", "Active", "Console (VT 2)"],
            ["emma", "Emma Kid", "5", "Disconnected", "Console (VT 3)"],
            ["user", "Sam User", "12", "Active", "Remote from laptop"],
            ["user", "Sam User", "27", "Active", "Remote Desktop from 192.0.2.7"],
        ],
        "only Task Manager's own session names the first client"
    );
    let console = locked.last_mut().unwrap();
    (console.active, console.locked) = (true, true);
    let viewed = rows(locked.clone(), full_name, Some("27"), Some(&remote));
    assert_eq!(
        viewed[3].cells()[3],
        "Active",
        "the console keeps the lock while a client works in the session"
    );
    let remote = reprisebus::remote::Status { locked: true, ..remote };
    let viewed = rows(locked.clone(), full_name, Some("27"), Some(&remote));
    assert_eq!(viewed[3].cells()[3], "Locked", "the client's side locked reads Locked");
    assert_eq!(viewed[0].cells()[3], "Active", "other sessions follow logind");
    let idle = reprisebus::remote::Status::default();
    let alone = rows(locked, full_name, Some("27"), Some(&idle));
    assert_eq!(alone[3].cells()[3], "Locked", "a locked session with no client reads Locked");
    let plain = rows(sessions(), full_name, Some("2"), Some(&idle));
    assert_eq!(
        plain[0].cells()[3..],
        ["Active", "Console (VT 2)"],
        "with no client the row follows logind"
    );
}

#[test]
fn log_off_and_disconnect_take_the_compositor_logind_or_are_not_offered() {
    let all = sessions();
    let (desk, emma, ssh) = (&all[0], &all[1], &all[2]);
    let of = |s: &Session, id: &str, kind: &str, locked| Session {
        id: id.into(),
        kind: kind.into(),
        locked,
        ..s.clone()
    };
    let second = &of(desk, "70", "wayland", false);
    let text = &of(desk, "70", "tty", false);
    let unlocked = &of(emma, "5", "wayland", false);
    let may = |log_off, lock| May { log_off, lock };
    let (none, all) = (may(false, false), may(true, true));
    let (own, ssh_own) = (Some("2"), Some("12"));
    let (desktop, logind) = (Some(Route::Compositor), Some(Route::Logind));
    for (s, own, may, want, why) in [
        (desk, own, none, [desktop; 2], "the own session"),
        (ssh, ssh_own, none, [desktop, None], "the own session, with no login screen to go to"),
        (ssh, own, none, [logind; 2], "the user's own others, without polkit"),
        (text, own, none, [logind; 2], "a text login of the user"),
        (second, own, all, [None, logind], "another desktop of the user"),
        (emma, own, all, [logind, None], "another user's, locked already"),
        (emma, own, none, [None; 2], "polkit refuses both"),
        (unlocked, own, none, [None; 2], "polkit refuses both"),
        (unlocked, own, may(true, false), [logind, None], "polkit allows manage alone"),
        (unlocked, own, may(false, true), [None, logind], "polkit allows lock-sessions alone"),
        (desk, None, all, [None, logind], "the own session is unknown"),
        (ssh, None, all, [None, logind], "the own session is unknown"),
        (emma, None, all, [logind, None], "another user's, the own session unknown"),
    ] {
        let got = [Verb::LogOff, Verb::Disconnect].map(|v| route(s, v, own, 1000, may));
        assert_eq!(got, want, "{why}");
    }
}

#[test]
fn ids_sort_as_numbers() {
    let rows = rows(sessions(), full_name, None, None);
    let mut ids: Vec<&Row> = rows.iter().collect();
    ids.sort_by_key(|r| sort_key(r, ID));
    let ids: Vec<&str> = ids.iter().map(|r| r.session.id.as_str()).collect();
    assert_eq!(ids, ["2", "5", "12"]);
}

#[test]
fn a_failed_call_to_the_desktop_is_not_told_as_the_bus_words_it() {
    let late = reprisebus::error::reply("org.freedesktop.DBus.Error.NoReply", "Remote peer gone");
    let told = Told::Text(tr!("own-session-no-answer"));
    assert_eq!(own_session(Err(late), "log-off"), Err(Some(told)));
}
