use super::*;
use repriselogin::frame::{decode, encode};

fn anna() -> PasswdEntry {
    PasswdEntry {
        name: "anna".into(),
        uid: 1000,
        gid: 1000,
        gecos: "Anna Berg".into(),
        home: PathBuf::from("/home/anna"),
        shell: "/bin/bash".into(),
    }
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn modes_name_their_pam_service_and_argument() {
    let services: Vec<_> = MODES.iter().map(|m| m.service()).collect();
    assert_eq!(
        services,
        [
            "reprise-login",
            "reprise-login",
            "reprise-login-greeter",
            "reprise-login-autologin",
            "reprise-login-remote",
            "reprise-login-remote-nla",
            "reprise-login-check"
        ]
    );
    let opening = [Mode::Login, Mode::Autologin, Mode::Remote, Mode::RemoteNla];
    assert_eq!(
        opening.map(Mode::service),
        repriselogin::USER_SERVICES,
        "the modes that open a user session"
    );
    let args: Vec<_> = MODES.iter().map(|m| m.as_arg()).collect();
    assert_eq!(
        args[4..],
        ["remote", "remote-nla", "check"],
        "the remote and check modes' arguments"
    );
    for m in MODES {
        assert_eq!(Mode::parse(m.as_arg()), Some(m));
    }
    assert_eq!(Mode::parse("root"), None);
}

#[test]
fn a_greeter_worker_runs_only_for_the_greeter_account() {
    assert!(Mode::Greeter.runs_for(GREETER_USER, None));
    assert!(!Mode::Greeter.runs_for("anna", None));
    assert!(!Mode::Greeter.runs_for("root", Some("root")));
    for m in [Mode::Login, Mode::Reauth, Mode::Remote, Mode::RemoteNla, Mode::Check] {
        assert!(m.runs_for("anna", None));
    }
}

fn auth_line(stack: &str, module: &str) -> Option<usize> {
    (stack.lines()).position(|l| l.starts_with("auth") && l.contains(module))
}

#[test]
fn the_passwordless_stacks_check_the_account_before_pam_permit() {
    let greeter = include_str!("../../../../../data/pam.d/reprise-login-greeter");
    let guard = auth_line(greeter, "pam_succeed_if.so user = reprise-greeter");
    assert!(guard.is_some(), "{greeter}");
    assert!(guard < auth_line(greeter, "pam_permit.so"));
    let autologin = include_str!("../../../../../data/pam.d/reprise-login-autologin");
    let guard = auth_line(autologin, "pam_succeed_if.so uid >= 1000");
    assert!(guard.is_some(), "{autologin}");
    assert!(guard < auth_line(autologin, "pam_permit.so"));
    let nologin = auth_line(autologin, "pam_nologin.so");
    assert!(nologin.is_some() && nologin < auth_line(autologin, "pam_permit.so"), "{autologin}");
}

#[test]
fn the_login_stack_refuses_root_before_any_password_is_checked() {
    let login = include_str!("../../../../../data/pam.d/reprise-login");
    let delay = auth_line(login, "pam_faildelay.so delay=2000000");
    let guard = auth_line(login, "pam_succeed_if.so quiet_success uid ne 0");
    let include = auth_line(login, "system-login");
    assert!(delay.is_some() && delay < guard, "{login}");
    assert!(guard.is_some() && guard < include, "{login}");
    let guard = login.lines().nth(guard.unwrap()).unwrap();
    assert!(
        guard.contains("[success=ok user_unknown=ignore default=die]"),
        "an unknown user still reaches the password prompt: {guard}"
    );
}

#[test]
fn an_autologin_worker_runs_only_for_the_configured_user() {
    assert!(Mode::Autologin.runs_for("anna", Some("anna")));
    assert!(!Mode::Autologin.runs_for("root", Some("anna")));
    assert!(!Mode::Autologin.runs_for("anna", None));
}

#[test]
fn a_secret_prompt_round_trips_over_the_socket() {
    let (worker, mut daemon) = UnixStream::pair().unwrap();
    let daemon = std::thread::spawn(move || {
        let mut seen = Vec::new();
        for answer in [Some("hunter2"), None] {
            seen.push(read_msg::<FromWorker>(&mut daemon).unwrap());
            let answer = answer.map(|a| Zeroizing::new(a.to_owned()));
            write_msg(&mut daemon, &ToWorker::Answer(answer)).unwrap();
        }
        seen
    });
    let mut conv = SocketConverse::stoppable(worker, &NEVER, || {});
    let answer = conv.prompt(AuthKind::Secret, "Password:");
    assert_eq!(answer.as_deref().map(String::as_str), Some("hunter2"));
    assert_eq!(conv.prompt(AuthKind::Info, "Welcome"), None);
    assert!(!conv.ended().get());
    assert_eq!(
        daemon.join().unwrap(),
        [
            FromWorker::Prompt { kind: AuthKind::Secret, text: "Password:".into() },
            FromWorker::Prompt { kind: AuthKind::Info, text: "Welcome".into() },
        ]
    );
}

#[test]
fn cancel_while_prompting_ends_the_conversation() {
    let (worker, mut daemon) = UnixStream::pair().unwrap();
    worker.set_read_timeout(Some(reprisebus::testbus::CEILING)).unwrap();
    let mut conv = SocketConverse::stoppable(worker, &NEVER, || {});
    let ended = conv.ended();
    let daemon = std::thread::spawn(move || {
        let first = read_msg::<FromWorker>(&mut daemon).unwrap();
        write_msg(&mut daemon, &ToWorker::Cancel).unwrap();
        (first, read_msg::<FromWorker>(&mut daemon))
    });
    assert_eq!(conv.prompt(AuthKind::Secret, "Password:"), None);
    assert!(ended.get());
    assert_eq!(conv.prompt(AuthKind::Secret, "Password:"), None);
    drop(conv);
    let (first, after) = daemon.join().unwrap();
    assert!(matches!(first, FromWorker::Prompt { .. }), "{first:?}");
    assert_eq!(after.unwrap_err(), FrameError::Closed);
}

#[test]
fn a_closed_socket_ends_the_conversation() {
    let (worker, daemon) = UnixStream::pair().unwrap();
    drop(daemon);
    let mut conv = SocketConverse::stoppable(worker, &NEVER, || {});
    assert_eq!(conv.prompt(AuthKind::Visible, "login:"), None);
    assert!(conv.ended().get());
}

/// How often the worker was told to leave while PAM sent `asked`, the daemon answering with
/// `sent` and then closing the socket.
fn left(asked: &[AuthKind], sent: &[ToWorker]) -> u32 {
    thread_local!(static LEFT: Cell<u32> = const { Cell::new(0) });
    LEFT.set(0);
    let (worker, mut daemon) = UnixStream::pair().unwrap();
    for m in sent {
        write_msg(&mut daemon, m).unwrap();
    }
    daemon.shutdown(std::net::Shutdown::Write).unwrap();
    let mut conv = SocketConverse::stoppable(worker, &NEVER, || LEFT.set(LEFT.get() + 1));
    for kind in asked {
        conv.prompt(*kind, "text");
    }
    LEFT.get()
}

#[test]
fn a_login_ended_at_its_first_question_leaves_pam_there() {
    use AuthKind::{Info, Secret, Visible};
    for (asked, sent) in [
        (&[Secret][..], &[][..]),
        (&[Visible], &[]),
        (&[Secret], &[ToWorker::Cancel]),
        (&[Info, Secret], &[ToWorker::Answer(None)]),
        (&[Info, Secret], &[]),
    ] {
        assert_eq!(left(asked, sent), 1, "{asked:?} {sent:?}");
    }
    assert_eq!(left(&[Info], &[]), 0, "nothing was asked");
}

#[test]
fn a_login_that_tried_something_runs_on_to_be_counted() {
    use AuthKind::{Error, Secret, Visible};
    for (asked, sent) in [
        (&[Secret, Secret][..], &[answer("guess")][..]),
        (&[Secret, Secret], &[answer("guess"), ToWorker::Cancel]),
        (&[Visible, Secret], &[answer("anna")]),
        (&[Secret, Secret], &[ToWorker::Answer(None)]),
        (&[Error, Secret], &[ToWorker::Answer(None)]),
        (&[Error, Secret], &[]),
    ] {
        assert_eq!(left(asked, sent), 0, "{asked:?} {sent:?}");
    }
}

/// The exit code of a worker process whose PAM asks in `asks_in` and whose daemon queued `sent`
/// and hung up; `RAN_ON` when the question returned to PAM.
fn worker_status(asks_in: &str, sent: &[ToWorker]) -> Option<i32> {
    let (worker, mut daemon) = UnixStream::pair().unwrap();
    for m in sent {
        write_msg(&mut daemon, m).unwrap();
    }
    daemon.shutdown(std::net::Shutdown::Write).unwrap();
    let status = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "worker::tests::a_worker_leaves_pam_only_at_an_unanswered_login_question",
        ])
        .env(ASKS_IN, asks_in)
        .stdin(std::os::fd::OwnedFd::from(worker))
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    status.code()
}

const ASKS_IN: &str = "REPRISE_TEST_WORKER_ASKS_IN";
const RAN_ON: i32 = 42;

fn run_asking_worker(asks_in: &str) -> ! {
    use std::os::fd::AsFd;
    let sock = io::stdin().as_fd().try_clone_to_owned().unwrap();
    let calls = Calls::default();
    let start = |_: &str, _: &str, conv: Box<dyn Converse>| {
        Ok(FakePam {
            calls: calls.clone(),
            conv,
            prompt: PASSWORD.filter(|_| asks_in == "authenticate"),
            session_prompt: PASSWORD.filter(|_| asks_in == "open_session"),
            ..FakePam::new()
        })
    };
    login(
        Mode::Login,
        &mut UnixStream::from(sock),
        &NEVER,
        start,
        |_: &str| Ok(Some(anna())),
        &mut FakeVts::default(),
    );
    let calls = calls.borrow();
    if asks_in == "open_session" {
        assert_eq!(calls[calls.len() - 2..], ["open_session", "delete_cred"]);
    }
    std::process::exit(RAN_ON)
}

#[test]
fn a_worker_leaves_pam_only_at_an_unanswered_login_question() {
    if let Ok(asks_in) = std::env::var(ASKS_IN) {
        run_asking_worker(&asks_in);
    }
    let start = ToWorker::Start { vt: 7, background: true, interface: None };
    for (asks_in, sent, want) in [
        ("authenticate", vec![begin(None)], 1),
        ("authenticate", vec![begin(None), answer("guess")], RAN_ON),
        ("open_session", vec![begin(None), start], RAN_ON),
    ] {
        let status = worker_status(asks_in, &sent);
        assert_eq!(status, Some(want), "{asks_in} {sent:?}");
    }
}

#[test]
fn worker_messages_round_trip() {
    let to = [
        ToWorker::Begin {
            user: "anna".into(),
            autologin_user: Some("anna".into()),
            greeter_socket: true,
            rhost: Some("192.0.2.1".into()),
        },
        ToWorker::Answer(Some(Zeroizing::new("pw".into()))),
        ToWorker::Answer(None),
        ToWorker::Start { vt: 7, background: true, interface: None },
        ToWorker::Cancel,
    ];
    for m in to {
        let frame = encode(&m).unwrap();
        assert_eq!(decode::<ToWorker>(&frame[4..]).unwrap(), m);
    }
    let from = [
        FromWorker::Prompt { kind: AuthKind::Visible, text: "login:".into() },
        FromWorker::Changing,
        FromWorker::Authenticated { user: "anna".into(), uid: 1000, expired: false },
        FromWorker::Authenticated { user: "anna".into(), uid: 1000, expired: true },
        FromWorker::Started { session_id: "3".into(), uid: 1000 },
        FromWorker::Failed { kind: ErrorKind::Auth, text: "Authentication failure".into() },
    ];
    for m in from {
        let frame = encode(&m).unwrap();
        assert_eq!(decode::<FromWorker>(&frame[4..]).unwrap(), m);
    }
}

#[test]
fn an_answer_round_trips_in_hex_under_its_tag() {
    let sent = ToWorker::Answer(Some(Zeroizing::new("pa\"ss\\word".into())));
    let frame = encode(&sent).unwrap();
    assert_eq!(
        std::str::from_utf8(&frame[4..]).unwrap(),
        r#"{"type":"answer","body":"70612273735c776f7264"}"#
    );
    assert_eq!(decode::<ToWorker>(&frame[4..]).unwrap(), sent);
    let none = encode(&ToWorker::Answer(None)).unwrap();
    assert_eq!(std::str::from_utf8(&none[4..]).unwrap(), r#"{"type":"answer","body":null}"#);
    assert!(decode::<ToWorker>(br#"{"type":"answer","body":"pa\"ss"}"#).is_err());
}

#[test]
fn an_account_refusal_carries_pams_text_and_a_failed_password_the_fixed_one() {
    let err = |code, text: &str| PamError { code, text: text.into() };
    let expired = || Err((err(13, "User account has expired"), ErrorKind::Account));
    let (_, kind, text) = refusal(Ok(()), expired).expect("refused");
    assert_eq!((kind, text.as_str()), (ErrorKind::Account, "User account has expired"));
    let (_, kind, text) =
        refusal(Err(err(7, "Authentication failure")), || unreachable!()).expect("refused");
    assert_eq!((kind, text.as_str()), (ErrorKind::Auth, AUTH_FAILED));
    assert!(refusal(Ok(()), || Ok(())).is_none());
}

#[test]
fn a_missing_account_is_named_by_pams_user_only() {
    let err = account_of(Some("anna".into()), |_| Ok(None)).unwrap_err();
    assert_eq!(err, "anna has no passwd entry");
    assert_eq!(account_of(None, |_| unreachable!()).unwrap_err(), "PAM names no user");
}

#[test]
fn debug_of_an_answer_never_shows_it() {
    let m = ToWorker::Answer(Some(Zeroizing::new("hunter2".into())));
    assert_eq!(format!("{m:?}"), "Answer(<redacted>)");
    let begin = ToWorker::Begin {
        user: "hunter2".into(),
        autologin_user: None,
        greeter_socket: false,
        rhost: Some("192.0.2.1".into()),
    };
    assert_eq!(format!("{begin:?}"), "Begin { <redacted> }");
    assert_eq!(format!("{:?}", ToWorker::Answer(None)), "Answer(None)");
    assert_eq!(
        format!("{:?}", ToWorker::Start { vt: 7, background: true, interface: None }),
        "Start { vt: 7, background: true, interface: None }"
    );
}

#[test]
fn session_env_is_exactly_the_listed_variables() {
    let pam = pairs(&[("XDG_SESSION_ID", "3"), ("XDG_RUNTIME_DIR", "/run/user/1000")]);
    assert_eq!(
        session_env(&anna(), Mode::Login, pam),
        pairs(&[
            ("HOME", "/home/anna"),
            ("USER", "anna"),
            ("LOGNAME", "anna"),
            ("SHELL", "/bin/bash"),
            ("PATH", "/usr/local/sbin:/usr/local/bin:/usr/bin"),
            ("XDG_CURRENT_DESKTOP", "reprise"),
            ("DESKTOP_SESSION", "reprise"),
            ("REPRISE_LOGIN_SOCKET", "/run/reprise-login/session.sock"),
            ("XDG_SESSION_ID", "3"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
        ])
    );
}

#[test]
fn the_pam_environment_wins_a_clash() {
    let env = session_env(&anna(), Mode::Autologin, pairs(&[("PATH", "/opt/bin")]));
    let paths: Vec<_> = env.iter().filter(|(k, _)| k == "PATH").collect();
    assert_eq!(paths, [&("PATH".to_string(), "/opt/bin".to_string())]);
}

#[test]
fn the_greeter_gets_no_login_socket_variable() {
    let env = session_env(&anna(), Mode::Greeter, vec![]);
    assert!(env.iter().all(|(k, _)| k != "REPRISE_LOGIN_SOCKET"), "{env:?}");
    assert_eq!(env.len(), 7);
}

#[test]
fn session_argv_runs_the_login_shell() {
    let run = ["-c", "exec reprise"];
    for (shell, program, login) in [
        ("/bin/bash", "/bin/bash", &["/bin/bash", "-l"][..]),
        ("", "/bin/sh", &["/bin/sh", "-l"]),
        ("/bin/tcsh", "/bin/tcsh", &["-tcsh"]),
        ("/bin/csh", "/bin/csh", &["-tcsh"]),
    ] {
        let user = PasswdEntry { shell: shell.into(), ..anna() };
        let want = (program, [login, &run].concat());
        assert_eq!(session_argv(&user, Mode::Login, false), want);
        assert_eq!(session_argv(&user, Mode::Autologin, true), want);
    }
}

#[test]
fn the_greeter_argv_is_reprise_greeter_with_a_socket_only_when_asked() {
    let greeter = ["reprise", "--greeter", "--greeter-socket"];
    let user = anna();
    let argv = |socket| session_argv(&user, Mode::Greeter, socket);
    assert_eq!(argv(false), ("reprise", greeter[..2].to_vec()));
    assert_eq!(argv(true), ("reprise", greeter.to_vec()));
}

#[test]
fn a_session_that_ended_badly_is_a_warning_with_its_status_or_signal() {
    use log::Level::{Info, Warn};
    const CORE: c_int = 0x80;
    for (status, level, how) in [
        (0, Info, "ended"),
        (1 << 8, Warn, "ended with status 1"),
        (libc::SIGSEGV, Warn, "ended by signal 11"),
        (libc::SIGSEGV | CORE, Warn, "ended by signal 11, core dumped"),
        (libc::SIGTERM, Info, "ended by signal 15"),
    ] {
        assert_eq!(ended(status), (level, how.to_string()));
    }
}

#[test]
fn the_first_executable_on_the_path_wins() {
    let dir = tempfile::tempdir().unwrap();
    let (local, usr) = (dir.path().join("local"), dir.path().join("usr"));
    for (d, mode) in [(&local, 0o644), (&usr, 0o755)] {
        std::fs::create_dir(d).unwrap();
        std::fs::write(d.join("reprise"), "").unwrap();
        std::fs::set_permissions(d.join("reprise"), std::fs::Permissions::from_mode(mode)).unwrap();
    }
    let path = format!("{}:{}", local.display(), usr.display());
    assert_eq!(find_program("reprise", &path), Some(usr.join("reprise")));
    std::fs::set_permissions(local.join("reprise"), std::fs::Permissions::from_mode(0o755))
        .unwrap();
    assert_eq!(find_program("reprise", &path), Some(local.join("reprise")));
    assert_eq!(find_program("nothing", &path), None);
    assert_eq!(find_program("/bin/bash", &path), Some(PathBuf::from("/bin/bash")));
}

#[test]
fn locale_conf_gives_lang_and_lc_variables() {
    let conf = "# set by localectl\nLANG='de_DE.UTF-8'\nLANGUAGE=de:en\n\
                LC_TIME=\"en_GB.UTF-8\"\nKEYMAP=de\n\nLC_PAPER=de\0\0";
    let want = [("LANG", "de_DE.UTF-8"), ("LANGUAGE", "de:en"), ("LC_TIME", "en_GB.UTF-8")];
    assert_eq!(locale_env(conf), pairs(&want));
}

#[test]
fn every_session_gets_the_system_locale() {
    let conf = "LANG=de_DE.UTF-8\nLC_TIME=en_GB.UTF-8\n";
    for mode in [Mode::Greeter, Mode::Login, Mode::Autologin, Mode::Remote, Mode::RemoteNla] {
        let start = Start { vt: 7, background: false, interface: None };
        let vars = pam_vars(mode, start, conf);
        for want in [("LANG", "de_DE.UTF-8"), ("LC_TIME", "en_GB.UTF-8")] {
            assert!(
                vars.contains(&(want.0.into(), want.1.into())),
                "{mode:?} gets {want:?}: {vars:?}"
            );
        }
    }
}

#[test]
fn a_login_screens_interface_is_named_in_the_pam_environment() {
    for (interface, name) in [
        (Some(Interface::Classic), Some("classic")),
        (Some(Interface::Blue), Some("blue")),
        (Some(Interface::Glass), Some("glass")),
        (None, None),
    ] {
        let start = Start { vt: 7, background: false, interface };
        let vars = pam_vars(Mode::Login, start, "");
        let named =
            (vars.iter()).find(|(k, _)| k == "REPRISE_LOGIN_INTERFACE").map(|(_, v)| v.as_str());
        assert_eq!(named, name, "{interface:?}");
    }
}

static NEVER: AtomicBool = AtomicBool::new(false);

#[test]
fn a_stop_while_prompting_ends_the_conversation() {
    static STOPPED: AtomicBool = AtomicBool::new(false);
    let (worker, mut daemon) = UnixStream::pair().unwrap();
    worker.set_read_timeout(Some(Duration::from_millis(20))).unwrap();
    let mut conv = SocketConverse::stoppable(worker, &STOPPED, || {});
    let daemon = std::thread::spawn(move || {
        let prompt = read_msg::<FromWorker>(&mut daemon).unwrap();
        STOPPED.store(true, Ordering::Relaxed);
        (prompt, daemon)
    });
    assert_eq!(conv.prompt(AuthKind::Secret, "Password:"), None);
    assert!(conv.ended().get());
    let (prompt, _daemon) = daemon.join().unwrap();
    assert!(matches!(prompt, FromWorker::Prompt { .. }), "{prompt:?}");
}

#[test]
fn sigterm_ends_a_blocked_socket_read() {
    use std::os::unix::thread::JoinHandleExt;
    install_stop_handler().unwrap();
    let (worker, daemon) = UnixStream::pair().unwrap();
    worker.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
    let reader = std::thread::spawn(move || read_until_stopped::<ToWorker>(&worker, &STOP));
    std::thread::sleep(Duration::from_millis(50));
    // SAFETY: the thread is alive until joined below; SIGTERM has the stop handler.
    unsafe { libc::pthread_kill(reader.as_pthread_t(), libc::SIGTERM) };
    let r = reader.join().unwrap();
    assert!(matches!(r, Err(FrameError::Io(_))), "{r:?}");
    assert!(STOP.load(Ordering::Relaxed));
    drop(daemon);
}

#[test]
fn groups_added_by_setcred_reach_the_session() {
    let mut pam = FakePam { groups: vec![0], added: Some(990), ..FakePam::new() };
    assert_eq!(establish_creds(&mut pam, &[1000, 998]), Ok(vec![1000, 998, 990]));
    assert_eq!(*pam.calls.borrow(), ["setcred"]);
}

#[test]
fn a_getgroups_failure_after_setcred_deletes_the_credentials() {
    let mut pam = FakePam { groups_fail: true, ..FakePam::new() };
    assert!(establish_creds(&mut pam, &[1000]).is_err());
    assert_eq!(*pam.calls.borrow(), ["setcred", "delete_cred"]);
}

#[test]
fn a_refused_account_changes_no_password_and_a_refused_change_is_the_error() {
    use ffi::{PAM_AUTH_ERR, PAM_AUTHTOK_ERR, PAM_CONV_ERR, PAM_NEW_AUTHTOK_REQD};
    use ffi::{PAM_SUCCESS, PAM_TRY_AGAIN};
    let mismatches = vec![(3, PAM_TRY_AGAIN); 3];
    // What pam_deny answers on Debian after a wrong current password, and after a mistyped new one.
    let denied = |asks| vec![(3, PAM_TRY_AGAIN), (asks, PAM_AUTHTOK_ERR)];
    for (account, chauthtok, tries, code, kind) in [
        (PAM_AUTH_ERR, vec![], 0, PAM_AUTH_ERR, ErrorKind::Account),
        (
            PAM_NEW_AUTHTOK_REQD,
            vec![(1, PAM_AUTH_ERR)],
            1,
            PAM_AUTH_ERR,
            ErrorKind::CurrentPassword,
        ),
        (PAM_NEW_AUTHTOK_REQD, vec![(1, PAM_CONV_ERR)], 1, PAM_CONV_ERR, ErrorKind::Account),
        (PAM_NEW_AUTHTOK_REQD, vec![(3, PAM_TRY_AGAIN)], 2, PAM_SUCCESS, ErrorKind::Account),
        (PAM_NEW_AUTHTOK_REQD, mismatches, 3, PAM_TRY_AGAIN, ErrorKind::Account),
        (PAM_NEW_AUTHTOK_REQD, denied(1), 2, PAM_AUTHTOK_ERR, ErrorKind::CurrentPassword),
        (PAM_NEW_AUTHTOK_REQD, denied(3), 2, PAM_AUTHTOK_ERR, ErrorKind::Account),
    ] {
        let row = format!("{account} {chauthtok:?}");
        let (sock, _) = UnixStream::pair().unwrap();
        let conv = SocketConverse::stoppable(sock, &NEVER, || {});
        let asked = conv.asked.clone();
        let mut pam = FakePam {
            account,
            chauthtok: chauthtok.into_iter(),
            conv: Box::new(conv),
            ..FakePam::new()
        };
        let refused = status(code).map_err(|e| (e, kind));
        assert_eq!(pam.account(Some(&mut |_| Some(1000)), &asked), refused, "{row}");
        let calls = pam.calls.borrow();
        assert_eq!(calls[0], "acct_mgmt");
        assert_eq!(calls[1..], vec!["chauthtok"; tries], "{row}");
    }
}

fn disposition(sig: c_int) -> libc::sighandler_t {
    // SAFETY: a query of the disposition into a zeroed local.
    unsafe {
        let mut old: libc::sigaction = std::mem::zeroed();
        libc::sigaction(sig, std::ptr::null(), &mut old);
        old.sa_sigaction
    }
}

#[test]
fn the_worker_socket_times_out_reads_and_writes() {
    let (worker, _daemon) = UnixStream::pair().unwrap();
    prepare_socket(&worker).unwrap();
    assert_eq!(worker.read_timeout().unwrap(), Some(STOP_POLL));
    assert_eq!(worker.write_timeout().unwrap(), Some(WRITE_WAIT));
}

#[test]
fn the_remote_stacks_refuse_root_and_skip_faillock() {
    let remote = include_str!("../../../../../data/pam.d/reprise-login-remote");
    let root = auth_line(remote, "pam_succeed_if.so quiet_success uid ne 0");
    let shells = auth_line(remote, "pam_shells.so");
    let unix = auth_line(remote, "pam_unix.so");
    assert!(root.is_some() && root < shells && shells < unix, "{remote}");
    let unix = remote.lines().nth(unix.unwrap()).unwrap();
    assert!(unix.ends_with("pam_unix.so nodelay"), "{unix}");
    let faillock = (remote.lines()).any(|l| !l.starts_with('#') && l.contains("pam_faillock"));
    assert!(!faillock, "{remote}");

    let nla = include_str!("../../../../../data/pam.d/reprise-login-remote-nla");
    let uid = auth_line(nla, "pam_succeed_if.so uid >= 1000");
    let shells = auth_line(nla, "pam_shells.so");
    assert!(uid.is_some() && uid < shells, "{nla}");
    assert!(shells < auth_line(nla, "pam_permit.so"), "{nla}");
    let nologin = auth_line(nla, "pam_nologin.so");
    assert!(nologin.is_some() && nologin < auth_line(nla, "pam_permit.so"), "{nla}");
}

#[test]
fn the_check_stack_refuses_root_before_its_password() {
    let check = include_str!("../../../../../data/pam.d/reprise-login-check");
    let stack: Vec<Vec<&str>> = (check.lines())
        .filter(|l| !l.starts_with('#'))
        .map(|l| l.split_whitespace().collect())
        .collect();
    let root: Vec<&str> = "auth [success=ok user_unknown=ignore default=die] pam_succeed_if.so \
                           quiet_success uid ne 0"
        .split_whitespace()
        .collect();
    assert_eq!(
        stack,
        [root, vec!["auth", "include", "system-auth"], vec!["account", "include", "system-auth"]]
    );
}

type Calls = Rc<std::cell::RefCell<Vec<String>>>;

struct FakePam {
    calls: Calls,
    /// The services started, the hidden answers and the keyring's folder at `authenticate`.
    heard: Calls,
    conv: Box<dyn Converse>,
    prompt: Option<(AuthKind, &'static str)>,
    session_prompt: Option<(AuthKind, &'static str)>,
    /// The code `acct_mgmt` answers.
    account: c_int,
    /// How much the first calls of `chauthtok` ask, and their codes; the next one passes.
    chauthtok: std::vec::IntoIter<(usize, c_int)>,
    env: Vec<(String, String)>,
    groups: Vec<libc::gid_t>,
    /// The group `setcred` adds.
    added: Option<libc::gid_t>,
    groups_fail: bool,
}

fn status(code: c_int) -> Result<(), PamError> {
    match code {
        ffi::PAM_SUCCESS => Ok(()),
        code => Err(PamError { code, text: format!("PAM error {code}") }),
    }
}

impl FakePam {
    /// Asks nothing and lets every call pass.
    fn new() -> FakePam {
        FakePam {
            calls: Calls::default(),
            heard: Calls::default(),
            conv: Box::new(Unattended { refused: Rc::default() }),
            prompt: None,
            session_prompt: None,
            account: ffi::PAM_SUCCESS,
            chauthtok: Vec::new().into_iter(),
            env: Vec::new(),
            groups: Vec::new(),
            added: None,
            groups_fail: false,
        }
    }

    fn call(&self, call: impl Into<String>) -> Result<(), PamError> {
        self.calls.borrow_mut().push(call.into());
        Ok(())
    }

    fn ask(&mut self, prompt: Option<(AuthKind, &str)>) -> Result<(), PamError> {
        if let Some((kind, text)) = prompt {
            let Some(answer) = self.conv.prompt(kind, text) else {
                return status(ffi::PAM_CONV_ERR);
            };
            self.heard.borrow_mut().push(answer.to_string());
        }
        Ok(())
    }
}

impl LoginPam for FakePam {
    fn set_item_rhost(&mut self, rhost: Option<&str>) -> Result<(), PamError> {
        self.call(format!("set_item_rhost({rhost:?})"))
    }

    fn authenticate(&mut self) -> Result<(), PamError> {
        self.call("authenticate")?;
        let folder = self.env.iter().find(|(k, _)| k == KEYRING_CONTROL);
        self.heard.borrow_mut().extend(folder.map(|(_, folder)| folder.clone()));
        self.ask(self.prompt)
    }

    fn acct_mgmt(&mut self) -> Result<(), PamError> {
        self.call("acct_mgmt")?;
        status(self.account)
    }

    fn chauthtok(&mut self, flags: c_int) -> Result<(), PamError> {
        assert_eq!(flags, ffi::PAM_CHANGE_EXPIRED_AUTHTOK);
        let (asks, code) = self.chauthtok.next().unwrap_or((0, ffi::PAM_SUCCESS));
        for _ in 0..asks {
            let _ = self.ask(PASSWORD);
        }
        // What pam_gnome_keyring does: it needs the folder and, once the password is changed,
        // leaves that of its own daemon.
        let control = self.env.iter_mut().find(|(k, _)| k == KEYRING_CONTROL).unwrap();
        assert_eq!(control.1, "/run/user/1000/keyring");
        if code == ffi::PAM_SUCCESS {
            control.1 = "/home/ann/.cache/keyring-AB12CD".into();
        }
        self.call("chauthtok")?;
        status(code)
    }

    fn user(&self) -> Option<String> {
        Some("anna".into())
    }

    fn set_groups(&mut self, groups: &[libc::gid_t]) -> std::io::Result<()> {
        self.groups = groups.to_vec();
        Ok(())
    }

    fn establish_cred(&mut self) -> Result<(), PamError> {
        self.groups.extend(self.added);
        self.call("setcred")
    }

    fn groups(&self) -> std::io::Result<Vec<libc::gid_t>> {
        match self.groups_fail {
            true => Err(std::io::ErrorKind::OutOfMemory.into()),
            false => Ok(self.groups.clone()),
        }
    }

    fn delete_cred(&mut self) -> Result<(), PamError> {
        self.call("delete_cred")
    }

    fn set_tty(&mut self, tty: &str) -> Result<(), PamError> {
        self.env.push(("PAM_TTY".into(), tty.into()));
        Ok(())
    }

    fn putenv(&mut self, key: &str, value: Option<&str>) -> Result<(), PamError> {
        self.env.retain(|(k, _)| k != key);
        self.env.extend(value.map(|value| (key.into(), value.into())));
        Ok(())
    }

    fn open_session(&mut self) -> Result<(), PamError> {
        self.call("open_session")?;
        self.ask(self.session_prompt)
    }

    fn close_session(&mut self) -> Result<(), PamError> {
        self.call("close_session")
    }
}

/// The VTs' calls; `own` goes into PAM's log, so its place among PAM's calls shows.
#[derive(Default)]
struct FakeVts {
    vts: Vec<String>,
    calls: Calls,
    own_fails: bool,
}

impl Vts for FakeVts {
    type Held = ();

    fn hold(&mut self, vt: u16) -> std::io::Result<()> {
        self.vts.push(format!("hold({vt})"));
        Ok(())
    }

    fn own(&mut self, _: &()) -> std::io::Result<()> {
        self.calls.borrow_mut().push("own".into());
        match self.own_fails {
            true => Err(std::io::ErrorKind::PermissionDenied.into()),
            false => Ok(()),
        }
    }

    fn activate_and_wait(&mut self, vt: u16, _: &dyn Fn() -> bool) -> std::io::Result<()> {
        self.vts.push(format!("activate_and_wait({vt})"));
        Ok(())
    }
}

struct Ran {
    /// The exit status, or `None` when a session was opened.
    status: Option<i32>,
    pam: Vec<String>,
    heard: Vec<String>,
    vts: Vec<String>,
    env: Vec<(String, String)>,
    sent: Vec<FromWorker>,
}

/// The daemon's side closes after the `queued` messages.
fn run_login(mode: Mode, queued: Vec<ToWorker>, prompt: Option<(AuthKind, &'static str)>) -> Ran {
    run_login_with(mode, queued, prompt, false)
}

fn run_login_with(
    mode: Mode,
    queued: Vec<ToWorker>,
    prompt: Option<(AuthKind, &'static str)>,
    own_fails: bool,
) -> Ran {
    run_login_as(mode, queued, prompt, own_fails, ffi::PAM_SUCCESS)
}

fn run_login_as(
    mode: Mode,
    queued: Vec<ToWorker>,
    prompt: Option<(AuthKind, &'static str)>,
    own_fails: bool,
    account: c_int,
) -> Ran {
    let (mut worker, mut daemon) = UnixStream::pair().unwrap();
    for m in &queued {
        write_msg(&mut daemon, m).unwrap();
    }
    daemon.shutdown(std::net::Shutdown::Write).unwrap();
    let calls = Calls::default();
    let heard = Calls::default();
    let start = |service: &str, _: &str, conv: Box<dyn Converse>| {
        heard.borrow_mut().push(service.into());
        let (calls, heard) = (calls.clone(), heard.clone());
        let chauthtok = vec![(3, ffi::PAM_SUCCESS)].into_iter();
        Ok(FakePam { calls, heard, conv, prompt, account, chauthtok, ..FakePam::new() })
    };
    let mut vts = FakeVts { calls: calls.clone(), own_fails, ..FakeVts::default() };
    let lookup = |_: &str| Ok(Some(anna()));
    let (status, env) = match login(mode, &mut worker, &NEVER, start, lookup, &mut vts) {
        Login::Done(status) => (Some(status), Vec::new()),
        Login::Opened(opened) => (None, opened.pam.env),
    };
    drop(worker);
    let mut sent = Vec::new();
    while let Ok(m) = read_msg::<FromWorker>(&mut daemon) {
        sent.push(m);
    }
    let (pam, heard) = (calls.take(), heard.take());
    Ran { status, pam, heard, vts: vts.vts, env, sent }
}

fn begin(rhost: Option<&str>) -> ToWorker {
    ToWorker::Begin {
        user: "anna".into(),
        autologin_user: None,
        greeter_socket: false,
        rhost: rhost.map(str::to_owned),
    }
}

fn answer(pw: &str) -> ToWorker {
    ToWorker::Answer(Some(Zeroizing::new(pw.into())))
}

const PASSWORD: Option<(AuthKind, &str)> = Some((AuthKind::Secret, "Password:"));

#[test]
fn rhost_is_set_for_authentication_and_cleared_before_the_session_opens() {
    let start = ToWorker::Start { vt: 7, background: true, interface: None };
    let queued = vec![begin(Some("192.0.2.7")), answer("pw"), start];
    let ran = run_login(Mode::Remote, queued, PASSWORD);
    assert_eq!(ran.status, None, "the session opened: {:?}", ran.sent);
    assert_eq!(
        ran.pam,
        [
            r#"set_item_rhost(Some("192.0.2.7"))"#,
            "authenticate",
            "acct_mgmt",
            "set_item_rhost(None)",
            "setcred",
            "open_session",
            "own"
        ],
        "no process a session module forks gets the VT as its terminal"
    );
    assert_eq!(
        ran.sent,
        [
            FromWorker::Prompt { kind: AuthKind::Secret, text: "Password:".into() },
            FromWorker::Authenticated { user: "anna".into(), uid: 1000, expired: false }
        ],
        "a remote login relays its prompt as a console one does"
    );
}

#[test]
fn a_background_start_never_activates_the_vt() {
    let start = |background| ToWorker::Start { vt: 7, background, interface: None };
    let queued = vec![begin(Some("192.0.2.7")), answer("pw"), start(true)];
    let ran = run_login(Mode::Remote, queued, PASSWORD);
    assert_eq!(ran.status, None);
    assert_eq!(ran.vts, ["hold(7)"]);
    let console = run_login(Mode::Login, vec![begin(None), answer("pw"), start(false)], PASSWORD);
    assert_eq!(console.vts, ["hold(7)", "activate_and_wait(7)"]);
    let marker = (BACKGROUND_ENV.to_owned(), "1".to_owned());
    assert!(ran.env.contains(&marker), "the session's compositor starts locked");
    assert!(!console.env.contains(&marker));
    let others: Vec<_> = ran.env.iter().filter(|e| **e != marker).cloned().collect();
    assert_eq!(others, console.env, "a background session's tty and XDG variables");
    for want in [
        ("PAM_TTY", "tty7"),
        ("XDG_VTNR", "7"),
        ("XDG_SESSION_CLASS", "user"),
        ("XDG_SESSION_TYPE", "wayland"),
    ] {
        assert!(ran.env.contains(&(want.0.into(), want.1.into())), "{want:?}");
    }
}

#[test]
fn a_vt_the_worker_cannot_own_closes_the_session() {
    let start = ToWorker::Start { vt: 7, background: true, interface: None };
    let queued = vec![begin(Some("192.0.2.7")), answer("pw"), start];
    let ran = run_login_with(Mode::Remote, queued, PASSWORD, true);
    assert_eq!(ran.status, Some(1));
    assert_eq!(
        ran.pam[ran.pam.len() - 4..],
        ["open_session", "own", "close_session", "delete_cred"]
    );
    assert!(
        matches!(ran.sent.last(), Some(FromWorker::Failed { kind: ErrorKind::Failed, .. })),
        "{:?}",
        ran.sent
    );
}

#[test]
fn a_remote_nla_worker_relays_no_prompt() {
    let ran = run_login(Mode::RemoteNla, vec![begin(Some("192.0.2.7"))], PASSWORD);
    assert_eq!(ran.status, Some(1));
    assert_eq!(
        ran.sent,
        [FromWorker::Failed { kind: ErrorKind::Refused, text: REFUSED_PROMPT.into() }]
    );
    assert_eq!(ran.pam, [r#"set_item_rhost(Some("192.0.2.7"))"#, "authenticate"]);
}

#[test]
fn a_check_worker_ends_after_authenticated_and_opens_nothing() {
    let start = ToWorker::Start { vt: 7, background: false, interface: None };
    let ran = run_login(Mode::Check, vec![begin(None), answer("pw"), start], PASSWORD);
    assert_eq!(ran.status, Some(0));
    assert_eq!(ran.pam, ["authenticate", "acct_mgmt"]);
    assert!(ran.vts.is_empty(), "{:?}", ran.vts);
    assert_eq!(
        ran.sent,
        [
            FromWorker::Prompt { kind: AuthKind::Secret, text: "Password:".into() },
            FromWorker::Authenticated { user: "anna".into(), uid: 1000, expired: false }
        ]
    );
}

fn pty_slave() -> (std::os::fd::OwnedFd, CString) {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: posix_openpt returns a new fd or -1, which the check below catches.
    let master = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY) };
    assert!(master >= 0, "{}", io::Error::last_os_error());
    // SAFETY: the fd was just opened, and nothing else owns it.
    let master = unsafe { OwnedFd::from_raw_fd(master) };
    let mut name = [0 as c_char; 128];
    // SAFETY: each call takes the open master fd, and ptsname_r a buffer of the length passed.
    unsafe {
        assert_eq!(libc::grantpt(master.as_raw_fd()), 0);
        assert_eq!(libc::unlockpt(master.as_raw_fd()), 0);
        assert_eq!(libc::ptsname_r(master.as_raw_fd(), name.as_mut_ptr(), name.len()), 0);
    }
    // SAFETY: ptsname_r wrote a NUL-terminated path into `name`.
    let slave = unsafe { std::ffi::CStr::from_ptr(name.as_ptr()) }.to_owned();
    (master, slave)
}

#[test]
fn a_session_gets_no_controlling_terminal() {
    let (_master, slave) = pty_slave();
    // SAFETY: open, dup2 and isatty are async-signal-safe, and `slave` was made before the fork.
    let code = in_child(|| unsafe {
        // A terminal on stdin, as a worker started from one has.
        let tty = libc::open(slave.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
        if tty < 0 || libc::dup2(tty, 0) < 0 {
            return 4;
        }
        match own_session() {
            Err(_) => 2,
            Ok(()) if libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR) >= 0 => 1,
            Ok(()) if libc::isatty(0) == 1 => 3,
            Ok(()) => 0,
        }
    });
    assert_eq!(code, 0, "1: /dev/tty opened; 2: setup failed; 3: stdin a tty; 4: no pty");
}

#[test]
fn the_login_screen_runs_with_no_new_privs() {
    let set = vec!["sh", "-c", "grep -q '^NoNewPrivs:.1$' /proc/self/status"];
    let launch = Launch::new(&anna(), Mode::Greeter, ("/bin/sh", set), vec![], vec![]).unwrap();
    // SAFETY: the child is right after its fork, and `launch` was made before it.
    assert_eq!(in_child(|| unsafe { launch.run() }), 0);
}

fn in_child(body: impl FnOnce() -> c_int) -> c_int {
    // SAFETY: the child makes only async-signal-safe calls before `_exit`.
    let child = unsafe { libc::fork() };
    assert!(child >= 0, "{}", io::Error::last_os_error());
    if child == 0 {
        let code = body();
        // SAFETY: the child ends here without unwinding into the test harness.
        unsafe { libc::_exit(code) };
    }
    let mut status = 0;
    // SAFETY: `child` is this process's child and `status` outlives the call.
    assert_eq!(unsafe { libc::waitpid(child, &mut status, 0) }, child);
    assert!(libc::WIFEXITED(status), "{status:#x}");
    libc::WEXITSTATUS(status)
}

#[test]
fn only_owning_the_vt_makes_the_worker_deaf_to_its_signals() {
    let (_master, slave) = pty_slave();
    let ignored = || TERMINAL_SIGNALS.iter().all(|&sig| disposition(sig) == libc::SIG_IGN);
    let code = in_child(|| {
        // A shell's background job starts with SIGINT and SIGQUIT ignored; start from defaults.
        for sig in TERMINAL_SIGNALS {
            // SAFETY: signal sets a disposition, not a handler.
            unsafe { libc::signal(sig, libc::SIG_DFL) };
        }
        if lead_session().is_err() {
            return 2;
        }
        // SAFETY: getsid and getpid take no pointers.
        if unsafe { libc::getsid(0) != libc::getpid() } {
            return 3;
        }
        // PAM's session modules run here, and their helpers inherit the dispositions.
        if TERMINAL_SIGNALS.iter().any(|&sig| disposition(sig) == libc::SIG_IGN) {
            return 4;
        }
        // SAFETY: open takes `slave`, made before the fork; the fd is new and owned by `held`.
        let held = unsafe {
            let fd = libc::open(slave.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
            if fd < 0 {
                return 5;
            }
            <File as std::os::fd::FromRawFd>::from_raw_fd(fd)
        };
        if Console.own(&held).is_err() {
            return 6;
        }
        match ignored() {
            true => 0,
            false => 1,
        }
    });
    assert_eq!(
        code, 0,
        "0: SIGHUP, SIGINT, SIGQUIT and SIGTSTP ignored once the VT is owned; 1: a signal not ignored; 2: setsid failed; 3: not a session leader; 4: ignored before the VT is owned; 5: no pty; 6: the VT not owned"
    );
}

#[test]
fn no_process_outside_the_worker_can_claim_its_vt() {
    let (_master, slave) = pty_slave();
    let code = in_child(|| {
        // SAFETY: open, fork, waitpid and _exit are async-signal-safe, and `slave` was made before
        // the fork; `held` owns the fd open made.
        unsafe {
            // The VT as `vt::hold` opens it.
            let held = libc::open(slave.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
            if held < 0 {
                return 5;
            }
            let held = <File as std::os::fd::FromRawFd>::from_raw_fd(held);
            if lead_session().is_err() || Console.own(&held).is_err() {
                return 6;
            }
            // A process of the session, which may open the VT by path once logind gives its
            // user the VT.
            let session = libc::fork();
            if session == 0 {
                libc::_exit(match own_session() {
                    Err(_) => 2,
                    Ok(()) if libc::open(slave.as_ptr(), libc::O_RDWR) < 0 => 3,
                    Ok(()) if libc::open(c"/dev/tty".as_ptr(), libc::O_RDWR) >= 0 => 1,
                    Ok(()) => 0,
                });
            }
            let mut status = 0;
            if session < 0
                || libc::waitpid(session, &mut status, 0) != session
                || !libc::WIFEXITED(status)
            {
                return 7;
            }
            libc::WEXITSTATUS(status)
        }
    });
    assert_eq!(
        code, 0,
        "0: the VT stays the worker's; 1: the session process claimed it; 2: own_session failed; 3: the VT did not open; 5: no pty; 6: the worker could not own it; 7: no session process"
    );
}

#[test]
fn a_refused_login_logs_no_name() {
    reprisebus::testbus::logged();
    let mut typed = begin(None);
    if let ToWorker::Begin { user, .. } = &mut typed {
        *user = "typed4711".into();
    }
    let queued = vec![typed, answer("pw")];
    let ran = run_login_as(Mode::Login, queued, PASSWORD, false, ffi::PAM_AUTH_ERR);
    assert_eq!(ran.status, Some(1));
    let lines = reprisebus::testbus::logged();
    assert!(lines.iter().any(|l| l.contains("PAM error 7")), "{lines:?}");
    assert!(!lines.iter().any(|l| l.contains("typed4711")), "{lines:?}");
}

#[test]
fn only_a_new_login_changes_an_expired_password_and_any_other_check_reports_it() {
    let authed = |expired| FromWorker::Authenticated { user: "anna".into(), uid: 1000, expired };
    for (mode, rhost, prompt) in [
        (Mode::Reauth, None, PASSWORD),
        (Mode::Remote, Some("192.0.2.7"), PASSWORD),
        (Mode::RemoteNla, Some("192.0.2.7"), None),
        (Mode::Check, None, PASSWORD),
    ] {
        let queued = vec![begin(rhost), answer("pw")];
        let ran = run_login_as(mode, queued, prompt, false, ffi::PAM_NEW_AUTHTOK_REQD);
        assert!(!ran.pam.contains(&"chauthtok".into()), "{mode:?}: {:?}", ran.pam);
        assert_eq!(ran.sent.last(), Some(&authed(true)), "{mode:?}");
        assert!(!ran.sent.contains(&FromWorker::Changing), "{mode:?}");
    }
    let start = ToWorker::Start { vt: 7, background: false, interface: None };
    let answers = ["pw", "pw", "new", "new"].map(answer);
    let queued = [begin(None)].into_iter().chain(answers).chain([start]).collect();
    let ran = run_login_as(Mode::Login, queued, PASSWORD, false, ffi::PAM_NEW_AUTHTOK_REQD);
    let login = ["reprise-login", "pw", "pw", "new", "new"];
    let keyring = ["reprise-login-keyring", "/run/user/1000/keyring", "new"];
    assert_eq!(ran.heard, [&login[..], &keyring].concat());
    let pam = ["authenticate", "acct_mgmt", "chauthtok", "setcred", "open_session"];
    assert_eq!(ran.pam, [&pam[..], &["own", "authenticate"]].concat());
    let told = ran.sent.into_iter().filter(|m| !matches!(m, FromWorker::Prompt { .. }));
    assert_eq!(told.collect::<Vec<_>>(), [FromWorker::Changing, authed(false)]);
    assert!(!ran.env.iter().any(|(k, _)| k == KEYRING_CONTROL), "{:?}", ran.env);
}

#[test]
fn a_worker_that_crashes_leaves_no_dump() {
    // The limit and the flag are the whole process's.
    if !reprisebus::testsession::alone(|_| ()) {
        return;
    }
    let (daemon, ours) = UnixStream::pair().unwrap();
    drop(daemon);
    assert_eq!(worker_main(Mode::Login, ours), 1);
    use rustix::process::{DumpableBehavior, Resource, dumpable_behavior, getrlimit};
    assert_eq!(dumpable_behavior().unwrap(), DumpableBehavior::NotDumpable);
    assert_eq!(getrlimit(Resource::Core).current, Some(1));
}
