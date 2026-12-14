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

/// What logind lists on a computer where `user` is at the screen, `emma` runs behind them, `user`
/// also has a shell over ssh, and the login screen and a logged-off session linger.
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
        Session {
            class: "greeter".into(),
            ..session("c1", 964, "reprise-greeter", 1)
        },
        Session {
            state: "closing".into(),
            ..session("4", 1002, "max", 4)
        },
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
    let row = |s: Session| Row {
        session: s,
        full_name: String::new(),
        viewer: None,
    };
    let s = session("3", 1000, "u", 2);
    let locked_at_screen = Session {
        active: true,
        ..s.clone()
    };
    assert_eq!(row(locked_at_screen).status(), Status::Locked);
    assert_eq!(
        row(s.clone()).status(),
        Status::Disconnected,
        "behind another session, locked or not"
    );
    let rdp = Session {
        remote: true,
        remote_host: "10.0.0.5".into(),
        service: "reprise-login-remote-nla".into(),
        vt: 0,
        ..s.clone()
    };
    assert_eq!(row(rdp.clone()).client(), "Remote Desktop from 10.0.0.5");
    let rdp = Session {
        remote_host: String::new(),
        ..rdp
    };
    assert_eq!(row(rdp).client(), "Remote Desktop");
    let no_vt = Session { vt: 0, ..s };
    assert_eq!(row(no_vt).client(), "Console");
}

#[test]
fn the_own_session_viewed_over_remote_desktop_reads_its_status_from_its_server() {
    let mut all = sessions();
    all.push(Session {
        locked: false,
        ..session("27", 1000, "user", 7)
    });
    let client = |address: &str| reprisebus::remote::Client {
        address: address.into(),
        user: "user".into(),
        since: 0,
    };
    let remote = reprisebus::remote::Status {
        clients: vec![
            client("[::ffff:192.0.2.7]:44296"),
            client("192.0.2.8:50000"),
        ],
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
            [
                "user",
                "Sam User",
                "27",
                "Active",
                "Remote Desktop from 192.0.2.7"
            ],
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
    let remote = reprisebus::remote::Status {
        locked: true,
        ..remote
    };
    let viewed = rows(locked.clone(), full_name, Some("27"), Some(&remote));
    assert_eq!(
        viewed[3].cells()[3],
        "Locked",
        "the client's side locked reads Locked"
    );
    assert_eq!(
        viewed[0].cells()[3],
        "Active",
        "other sessions follow logind"
    );
    let idle = reprisebus::remote::Status::default();
    let alone = rows(locked, full_name, Some("27"), Some(&idle));
    assert_eq!(
        alone[3].cells()[3],
        "Locked",
        "a locked session with no client reads Locked"
    );
    let plain = rows(sessions(), full_name, Some("2"), Some(&idle));
    assert_eq!(
        plain[0].cells()[3..],
        ["Active", "Console (VT 2)"],
        "with no client the row follows logind"
    );
}

const NONE: May = May {
    log_off: false,
    lock: false,
};

#[test]
fn only_the_compositor_s_session_goes_through_the_compositor() {
    let all = sessions();
    let (desk, emma, ssh) = (&all[0], &all[1], &all[2]);
    for verb in [Verb::LogOff, Verb::Disconnect] {
        assert_eq!(route(desk, verb, Some("2"), 1000), Route::Compositor);
        assert_eq!(
            route(ssh, verb, Some("2"), 1000),
            Route::Logind,
            "another session of the same user ends alone"
        );
        assert_eq!(route(emma, verb, Some("2"), 1000), Route::Logind);
        assert_eq!(
            route(ssh, verb, Some("12"), 1000),
            Route::Compositor,
            "Task Manager shown on a desktop over ssh"
        );
    }
    assert_eq!(
        route(desk, Verb::LogOff, None, 1000),
        Route::Refused,
        "with the compositor's session unknown, any session of the user may be it"
    );
    assert_eq!(route(ssh, Verb::LogOff, None, 1000), Route::Refused);
    assert_eq!(route(emma, Verb::LogOff, None, 1000), Route::Logind);
    let second_desktop = Session {
        id: "70".into(),
        vt: 8,
        ..desk.clone()
    };
    assert_eq!(
        route(&second_desktop, Verb::LogOff, Some("2"), 1000),
        Route::Refused,
        "another desktop of the user holds work only its own compositor asks about"
    );
    assert_eq!(
        route(&second_desktop, Verb::Disconnect, Some("2"), 1000),
        Route::Logind
    );
    let text_login = Session {
        kind: "tty".into(),
        ..second_desktop.clone()
    };
    assert_eq!(
        route(&text_login, Verb::LogOff, Some("2"), 1000),
        Route::Logind,
        "a text login of the user ends through logind"
    );
    assert_eq!(
        route(&second_desktop, Verb::LogOff, Some("70"), 1000),
        Route::Compositor
    );
    assert_eq!(
        route(desk, Verb::Disconnect, None, 1000),
        Route::Logind,
        "locking loses nothing"
    );
}

#[test]
fn the_own_sessions_log_off_and_disconnect_others_need_polkit() {
    let rows = rows(sessions(), full_name, None, None);
    let (desk, emma, ssh) = (&rows[0], &rows[1], &rows[2]);
    let own = Some("2");
    assert_eq!(
        allowed(desk, own, 1000, NONE),
        Allowed {
            log_off: true,
            disconnect: true
        },
        "a standard user leaves their own session"
    );
    assert_eq!(
        allowed(ssh, Some("12"), 1000, NONE),
        Allowed {
            log_off: true,
            disconnect: false
        },
        "a session reprise-login did not open has no login screen to go to"
    );
    assert_eq!(
        allowed(ssh, own, 1000, NONE),
        Allowed {
            log_off: true,
            disconnect: true
        },
        "logind lets a user end and lock their own other sessions"
    );
    assert_eq!(
        allowed(emma, own, 1000, May::ALL),
        Allowed {
            log_off: true,
            disconnect: false
        },
        "an administrator logs off another user; a locked session is disconnected already"
    );
    let unlocked = Row {
        session: Session {
            locked: false,
            ..emma.session.clone()
        },
        ..emma.clone()
    };
    let lock_only = May {
        log_off: false,
        lock: true,
    };
    assert_eq!(
        allowed(&unlocked, own, 1000, lock_only),
        Allowed {
            log_off: false,
            disconnect: true
        },
        "Disconnect follows polkit's lock-sessions, Log Off its manage"
    );
    assert_eq!(
        allowed(emma, own, 1000, NONE),
        Allowed::default(),
        "polkit lets this user touch no other user's session"
    );
    assert_eq!(
        allowed(ssh, None, 1000, May::ALL),
        Allowed {
            log_off: false,
            disconnect: true
        },
        "no own session found: the user's sessions are not logged off"
    );
    assert!(allowed(emma, None, 1000, May::ALL).log_off);
}

#[test]
fn ids_sort_as_numbers() {
    let rows = rows(sessions(), full_name, None, None);
    let mut ids: Vec<&Row> = rows.iter().collect();
    ids.sort_by_key(|r| sort_key(r, ID));
    let ids: Vec<&str> = ids.iter().map(|r| r.session.id.as_str()).collect();
    assert_eq!(ids, ["2", "5", "12"]);
}
