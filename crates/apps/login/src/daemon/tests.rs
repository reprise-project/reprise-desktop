use repriselogin::frame::{MAX_FRAME, encode};
use repriselogin::greeter::{AuthKind, ErrorKind, Greeting, Note};
use repriselogin::machine::{Background, LoginConfig, LoginOutput, MachineConfig};
use repriselogin::{GREETER_USER, Interface};
use zeroize::Zeroizing;

use super::*;

const GREETER: WorkerId = WorkerId(1);

fn user(name: &str) -> UserEntry {
    UserEntry {
        name: name.into(),
        real_name: name.to_uppercase(),
        picture: None,
        note: None,
    }
}

fn world() -> World {
    World {
        users: vec![user("anna"), user("bert")],
        keyboard: Keyboard {
            layout: "de".into(),
            ..Keyboard::default()
        },
        kernel_open: 0,
        active_vt: 1,
        user_sessions: 0,
        login_sessions: Vec::new(),
    }
}

pub(super) fn logind(
    id: &str,
    user: &str,
    uid: u32,
    vt: u16,
    class: &str,
    service: &str,
) -> LogindSession {
    LogindSession {
        id: id.into(),
        user: user.into(),
        uid,
        vt,
        seat: "seat0".into(),
        class: class.into(),
        service: service.into(),
        closing: false,
    }
}

pub(super) fn closing(s: LogindSession) -> LogindSession {
    LogindSession { closing: true, ..s }
}

fn anna_on_7() -> LogindSession {
    logind("c1", "anna", 1000, 7, "user", "reprise-login")
}

pub(super) fn greeter_spawn(w: u32) -> Vec<Effect> {
    let mut effects = spawn(w, Mode::Greeter, GREETER_USER);
    effects.extend(start_on(w, 1));
    effects
}

/// Worker `w`'s spawn; a login's comes with its `AUTH_WAIT`.
pub(super) fn spawn(w: u32, mode: Mode, user: &str) -> Vec<Effect> {
    let mut effects = vec![Effect::Spawn {
        worker: WorkerId(w),
        job: Job {
            mode,
            user: user.into(),
            autologin_user: None,
            greeter_socket: false,
            rhost: None,
        },
    }];
    if let Mode::Login | Mode::Reauth = mode {
        effects.push(Effect::Arm {
            timer: Timer::Auth(WorkerId(w)),
            after: AUTH_WAIT,
        });
    }
    effects
}

pub(super) fn reply(r: GreeterReply) -> Vec<Effect> {
    vec![Effect::Reply(r)]
}

fn error(kind: ErrorKind, text: &str) -> GreeterReply {
    GreeterReply::Error {
        kind,
        text: text.into(),
    }
}

pub(super) fn secret(text: &str) -> FromWorker {
    FromWorker::Prompt {
        kind: AuthKind::Secret,
        text: text.into(),
    }
}

pub(super) fn answer(text: &str) -> GreeterRequest {
    GreeterRequest::PostAuthResponse {
        response: Some(Zeroizing::new(text.into())),
    }
}

pub(super) fn create(user: &str) -> GreeterRequest {
    GreeterRequest::CreateSession { user: user.into() }
}

pub(super) fn authed(user: &str, uid: u32) -> FromWorker {
    FromWorker::Authenticated {
        user: user.into(),
        uid,
        expired: false,
    }
}

fn start_on(w: u32, vt: u16) -> Vec<Effect> {
    start_in(w, vt, None)
}

/// Worker `w`'s start on `vt` from a greeter last greeted in `interface`.
fn start_in(w: u32, vt: u16, interface: Option<Interface>) -> Vec<Effect> {
    vec![
        Effect::ToWorker {
            worker: WorkerId(w),
            msg: ToWorker::Start {
                vt,
                background: false,
                interface,
            },
        },
        Effect::Arm {
            timer: Timer::Start(WorkerId(w)),
            after: START_WAIT,
        },
    ]
}

pub(super) fn unlock(id: &str, generation: u32) -> Vec<Effect> {
    vec![
        Effect::UnlockSession(id.into()),
        Effect::Arm {
            timer: Timer::UnlockAck(generation),
            after: UNLOCK_WAIT,
        },
    ]
}

pub(super) fn started(id: &str, uid: u32) -> FromWorker {
    FromWorker::Started {
        session_id: id.into(),
        uid,
    }
}

/// `effects` less the fresh Greeting a running greeter gets last when it comes forward.
fn regreeted(mut effects: Vec<Effect>) -> Vec<Effect> {
    let last = effects.pop();
    assert!(
        matches!(last, Some(Effect::Reply(GreeterReply::Greeting(_)))),
        "{effects:?} then {last:?}"
    );
    effects
}

/// The switch to `vt` that ends a resume, with `user` remembered as the last one.
fn resumed(vt: u16, user: &str) -> Vec<Effect> {
    vec![
        Effect::SwitchTo(vt),
        Effect::Reply(GreeterReply::Success),
        Effect::Remember(Remembered {
            last_user: Some(user.into()),
            last_interface: None,
            last_outputs: Vec::new(),
            high_contrast: None,
        }),
    ]
}

fn is_refused(effects: &[Effect]) -> bool {
    matches!(
        effects,
        [Effect::Reply(GreeterReply::Error {
            kind: ErrorKind::Refused,
            ..
        })]
    )
}

/// A daemon driven by hand, with a clock the test moves.
pub(super) struct Run {
    pub(super) d: Daemon,
    pub(super) now: Instant,
    pub(super) world: World,
    /// Answers each `ResolveName` at once; `None` leaves them unanswered.
    pub(super) resolve: Option<fn(&str) -> Option<u32>>,
}

impl Run {
    fn new(config: LoginConfig, remembered: Remembered) -> Run {
        Run::machine(MachineConfig {
            login: config,
            ..MachineConfig::default()
        })
        .remembering(remembered)
    }

    pub(super) fn machine(config: MachineConfig) -> Run {
        Run {
            d: Daemon::new(config, Remembered::default()),
            now: Instant::now(),
            world: world(),
            resolve: Some(|_| None),
        }
    }

    fn remembering(mut self, remembered: Remembered) -> Run {
        self.d.remembered = remembered;
        self
    }

    /// Recovers nothing and starts, which brings up the greeter as worker 1.
    pub(super) fn booted() -> Run {
        Run::up(LoginConfig::default(), Remembered::default())
    }

    /// Like `booted`, with `config` and `remembered`.
    fn up(config: LoginConfig, remembered: Remembered) -> Run {
        let mut run = Run::new(config, remembered);
        assert_eq!(run.recover(vec![]), vec![]);
        assert_eq!(run.start(), greeter_spawn(1));
        run
    }

    /// Recovers anna's session on VT 7 and starts; her Switch User brings up the greeter as
    /// worker 1.
    pub(super) fn anna_switched(remembered: Remembered) -> Run {
        let mut run = Run::new(LoginConfig::default(), remembered);
        run.recover(vec![anna_on_7()]);
        assert_eq!(run.start(), vec![]);
        assert_eq!(
            run.session("c1", SessionRequest::SwitchUser),
            greeter_spawn(1)
        );
        run
    }

    /// Recovers `found` with c1 on screen.
    pub(super) fn recover(&mut self, found: Vec<LogindSession>) -> Vec<Effect> {
        self.d.recover(found, Some("c1"))
    }

    /// The daemon's start past its first effect, which starts the front on its port while remote
    /// logins are on and frees the port while they are off.
    pub(super) fn start(&mut self) -> Vec<Effect> {
        let mut out = self.d.start(self.now, &self.world);
        let remote = &self.d.config.remote;
        let front = match remote.enabled {
            true => FrontUnit::Start { port: remote.port },
            false => FrontUnit::Stop,
        };
        assert_eq!(out.first(), Some(&Effect::Front(front)), "{out:?}");
        out.remove(0);
        out
    }

    pub(super) fn on(&mut self, input: Input) -> Vec<Effect> {
        let effects = self.d.handle(self.now, &self.world, input);
        let Some(resolve) = self.resolve else {
            return effects;
        };
        let mut out = Vec::new();
        for effect in effects {
            match effect {
                Effect::ResolveName { id, name } => {
                    let uid = resolve(&name);
                    out.extend(self.on(Input::Resolved {
                        id,
                        uid,
                        failed: false,
                    }));
                }
                effect => out.push(effect),
            }
        }
        out
    }

    /// A request from the running greeter, or from worker 1 with none running.
    pub(super) fn greeter(&mut self, request: GreeterRequest) -> Vec<Effect> {
        self.on(Input::GreeterRequest(self.greeter_worker(), request))
    }

    fn greeter_gone(&mut self) -> Vec<Effect> {
        self.on(Input::GreeterGone(self.greeter_worker()))
    }

    fn greeter_worker(&self) -> WorkerId {
        self.d.greeter.as_ref().map_or(GREETER, |g| g.worker)
    }

    /// A message from worker `w`; logind lists the session a `Started` reports, on the VT the
    /// worker was told, while it is handled. The `SessionOf` an accepted `Started` must give is
    /// checked and left out of the effects returned.
    pub(super) fn worker(&mut self, w: u32, msg: FromWorker) -> Vec<Effect> {
        let worker = WorkerId(w);
        let (listed, recorded) = match &msg {
            FromWorker::Started { session_id, uid } => {
                let vt = self.d.session_vt(worker).unwrap_or(0);
                let authed = self.d.authed.get(&worker);
                let accepted = (self.d.acts_on_started(worker) || authed.is_some())
                    && authed.is_none_or(|a| a == uid);
                let recorded = accepted.then(|| Effect::SessionOf {
                    worker,
                    id: session_id.clone(),
                    uid: *uid,
                });
                (Some(logind(session_id, "", *uid, vt, "user", "")), recorded)
            }
            _ => (None, None),
        };
        let before = self.world.login_sessions.len();
        self.world.login_sessions.extend(listed);
        let mut effects = self.on(Input::Worker(worker, msg));
        self.world.login_sessions.truncate(before);
        if let Some(recorded) = recorded {
            let at = effects.iter().position(|e| *e == recorded);
            effects.remove(at.unwrap_or_else(|| panic!("{recorded:?} in {effects:?}")));
        }
        assert!(
            !(effects.iter()).any(|e| matches!(e, Effect::SessionOf { .. })),
            "{effects:?}"
        );
        effects
    }

    pub(super) fn exited(&mut self, w: u32) -> Vec<Effect> {
        self.on(Input::WorkerExited(WorkerId(w)))
    }

    /// A request from session `id` while it is on screen.
    pub(super) fn session(&mut self, id: &str, request: SessionRequest) -> Vec<Effect> {
        self.on(Input::Session {
            id: id.into(),
            request,
            seat_active: Some(id.into()),
        })
    }

    pub(super) fn removed(&mut self, id: &str, seat_active: Option<&str>) -> Vec<Effect> {
        self.on(Input::SessionRemoved {
            id: id.into(),
            seat_active: Ok(seat_active.map(Into::into)),
        })
    }

    /// seat0 shows session `id` on VT `vt`, and the console is on that VT.
    pub(super) fn shows(&mut self, id: &str, vt: u16) {
        self.world.active_vt = vt;
        let input = Input::SeatShows { id: id.into(), vt };
        assert_eq!(self.on(input), vec![]);
    }

    pub(super) fn closed(&mut self, id: &str, seat_active: Option<&str>) -> Vec<Effect> {
        self.on(Input::SessionClosed {
            id: id.into(),
            seat_active: Ok(seat_active.map(Into::into)),
        })
    }

    pub(super) fn greeting(&mut self) -> Greeting {
        let effects = self.greeter(GreeterRequest::Hello);
        let replies: Vec<_> = (effects.iter())
            .filter(|e| !matches!(e, Effect::FirstLayout(_)))
            .collect();
        match replies.as_slice() {
            [Effect::Reply(GreeterReply::Greeting(g))] => g.clone(),
            other => panic!("Hello is answered with one Greeting, got {other:?}"),
        }
    }

    /// Logs `user` in through worker `w` from the greeter and its session `id` starts on `vt`.
    pub(super) fn log_in(&mut self, w: u32, user: &str, uid: u32, id: &str, vt: u16) {
        assert_eq!(self.greeter(create(user)), spawn(w, Mode::Login, user));
        assert_eq!(
            self.worker(w, authed(user, uid)),
            reply(GreeterReply::Success)
        );
        assert_eq!(self.greeter(GreeterRequest::StartSession), start_on(w, vt));
        let effects = self.worker(w, started(id, uid));
        assert_eq!(
            effects[0],
            Effect::Reply(GreeterReply::Success),
            "{effects:?}"
        );
    }
}

#[test]
fn boot_with_no_session_starts_the_greeter_on_vt_1() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    assert_eq!(run.recover(vec![]), vec![]);
    assert_eq!(run.start(), greeter_spawn(1));
}

#[test]
fn only_a_greeter_job_carries_greeter_socket_and_only_when_set() {
    let config = LoginConfig {
        greeter_socket: true,
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    match run.start().as_slice() {
        [Effect::Spawn { job, .. }, ..] => assert!(job.greeter_socket, "{job:?}"),
        other => panic!("{other:?}"),
    }
    match run.greeter(create("anna")).as_slice() {
        [Effect::Spawn { job, .. }, ..] => assert!(!job.greeter_socket, "{job:?}"),
        other => panic!("{other:?}"),
    }
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    match run.start().as_slice() {
        [Effect::Spawn { job, .. }, ..] => assert!(!job.greeter_socket, "{job:?}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn boot_with_autologin_starts_that_user_on_vt_7_without_a_greeter() {
    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config.clone(), Remembered::default());
    assert_eq!(run.recover(vec![]), vec![]);
    assert_eq!(
        run.start(),
        vec![
            Effect::Spawn {
                worker: WorkerId(1),
                job: Job {
                    mode: Mode::Autologin,
                    user: "anna".into(),
                    autologin_user: Some("anna".into()),
                    greeter_socket: false,
                    rhost: None,
                },
            },
            Effect::ToWorker {
                worker: WorkerId(1),
                msg: ToWorker::Start {
                    vt: 7,
                    background: false,
                    interface: None,
                },
            },
            Effect::Arm {
                timer: Timer::Start(WorkerId(1)),
                after: START_WAIT,
            },
        ]
    );

    let mut run = Run::new(config, Remembered::default());
    let found = logind("c1", "anna", 1000, 7, "user", "reprise-login-autologin");
    assert_eq!(run.recover(vec![found]), vec![]);
    assert_eq!(run.start(), vec![], "the recovered session stays on screen");
}

#[test]
fn autologin_of_an_account_the_screen_would_not_list_shows_the_greeter() {
    let config = LoginConfig {
        autologin_user: Some("root".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    let effects = run.start();
    assert!(
        matches!(&effects[0], Effect::Log(log::Level::Info, text) if text.contains("root")),
        "{effects:?}"
    );
    assert_eq!(effects[1..], greeter_spawn(1)[..]);
}

#[test]
fn hello_greets_with_the_configured_interface_else_the_last_one() {
    let remembered = Remembered {
        last_user: None,
        last_interface: Some(Interface::Blue),
        last_outputs: Vec::new(),
        high_contrast: None,
    };
    let mut run = Run::up(LoginConfig::default(), remembered.clone());
    assert_eq!(run.greeting().interface, Interface::Blue);

    let config = LoginConfig {
        interface: Some(Interface::Glass),
        ..LoginConfig::default()
    };
    let mut run = Run::up(config, remembered);
    assert_eq!(run.greeting().interface, Interface::Glass);

    let mut run = Run::booted();
    assert_eq!(run.greeting().interface, Interface::Classic);
}

#[test]
fn a_login_starts_its_session_with_the_interface_the_greeter_was_greeted_in() {
    let remembered = Remembered {
        last_interface: Some(Interface::Glass),
        ..Remembered::default()
    };
    let mut run = Run::up(LoginConfig::default(), remembered);
    assert_eq!(run.greeting().interface, Interface::Glass);
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Login, "anna"));
    assert_eq!(
        run.worker(2, authed("anna", 1000)),
        reply(GreeterReply::Success)
    );
    assert_eq!(
        run.greeter(GreeterRequest::StartSession),
        start_in(2, 7, Some(Interface::Glass))
    );
}

#[test]
fn a_login_from_a_blue_login_screen_in_high_contrast_starts_its_session_in_classic() {
    let remembered = Remembered {
        last_interface: Some(Interface::Blue),
        high_contrast: Some(true),
        ..Remembered::default()
    };
    let mut run = Run::up(LoginConfig::default(), remembered);
    assert_eq!(run.greeting().interface, Interface::Blue);
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Login, "anna"));
    assert_eq!(
        run.worker(2, authed("anna", 1000)),
        reply(GreeterReply::Success)
    );
    assert_eq!(
        run.greeter(GreeterRequest::StartSession),
        start_in(2, 7, Some(Interface::Classic))
    );
}

#[test]
fn the_greeting_marks_users_with_a_session_logged_on() {
    let remembered = Remembered {
        last_user: Some("bert".into()),
        last_interface: None,
        last_outputs: Vec::new(),
        high_contrast: None,
    };
    let mut run = Run::anna_switched(remembered);
    assert_eq!(
        run.greeting(),
        Greeting {
            interface: Interface::Classic,
            show_users: true,
            users: vec![
                UserEntry {
                    note: Some(Note::LoggedOn),
                    ..user("anna")
                },
                user("bert"),
            ],
            last_user: Some("bert".into()),
            recent_user: Some("bert".into()),
            keyboard: world().keyboard,
            notice: Some(Notice::SwitchUser),
            outputs: Vec::new(),
            background: None,
            animation: true,
            color_scheme: None,
            high_contrast: None,
        }
    );
}

#[test]
fn an_account_added_or_removed_while_the_screen_shows_reaches_it() {
    let mut run = Run::booted();
    run.greeting();
    let greeted = |effects: &[Effect]| -> Option<Vec<String>> {
        effects.iter().find_map(|e| match e {
            Effect::Reply(GreeterReply::Greeting(g)) => {
                Some(g.users.iter().map(|u| u.name.clone()).collect())
            }
            _ => None,
        })
    };
    assert_eq!(greeted(&run.on(Input::AccountsChanged)), None, "unchanged");
    run.world.users.push(user("carl"));
    assert_eq!(
        greeted(&run.on(Input::AccountsChanged)),
        Some(vec!["anna".into(), "bert".into(), "carl".into()])
    );
    run.world.users.remove(0);
    assert_eq!(
        greeted(&run.on(Input::AccountsChanged)),
        Some(vec!["bert".into(), "carl".into()])
    );
}

#[test]
fn show_users_off_greets_with_no_users_and_a_typed_name_still_resumes() {
    let config = LoginConfig {
        show_users: false,
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    run.recover(vec![anna_on_7()]);
    assert_eq!(run.start(), vec![]);
    assert_eq!(
        run.session("c1", SessionRequest::SwitchUser),
        greeter_spawn(1)
    );
    let greeting = run.greeting();
    assert_eq!(
        (greeting.show_users, greeting.users, greeting.notice),
        (false, vec![], Some(Notice::SwitchUser))
    );
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Reauth, "anna"));
}

#[test]
fn the_greeting_carries_the_machine_outputs_background_and_color_scheme() {
    let outputs = vec![
        LoginOutput {
            quarters: 6,
            position: Some((0, 0)),
            primary: true,
            ..LoginOutput::named("DP-1")
        },
        LoginOutput::named("eDP-1"),
    ];
    let mut run = Run::machine(MachineConfig {
        login: LoginConfig {
            background: Some(Background::Picture),
            color_scheme: Some("High Contrast Black".into()),
            ..LoginConfig::default()
        },
        outputs: outputs.clone(),
        ..MachineConfig::default()
    });
    assert_eq!(run.recover(vec![]), vec![]);
    assert_eq!(run.start(), greeter_spawn(1));
    let g = run.greeting();
    assert_eq!(g.outputs, outputs);
    assert_eq!(g.background, Some(Background::Picture));
    assert_eq!(g.color_scheme.as_deref(), Some("High Contrast Black"));
}

/// The login screen's High Contrast switch to `on`: the state it remembers, and the switch the
/// fresh Greeting carries.
fn switch_high_contrast(run: &mut Run, on: bool) -> (Option<bool>, Option<bool>) {
    let effects = run.greeter(GreeterRequest::HighContrast { on });
    let [
        Effect::Remember(r),
        Effect::Reply(GreeterReply::Greeting(g)),
    ] = effects.as_slice()
    else {
        panic!("a change is remembered and greeted again, got {effects:?}");
    };
    (r.high_contrast, g.high_contrast)
}

#[test]
fn the_high_contrast_switch_is_remembered_and_switching_back_follows_login_toml_again() {
    let mut run = Run::booted();
    assert_eq!(run.greeting().high_contrast, None);
    assert_eq!(
        switch_high_contrast(&mut run, true),
        (Some(true), Some(true))
    );
    run.now += HIGH_CONTRAST_EVERY;
    assert_eq!(
        run.greeter(GreeterRequest::HighContrast { on: true }),
        vec![],
        "asking again for what is remembered changes nothing"
    );
    assert_eq!(switch_high_contrast(&mut run, false), (None, None));
    run.now += HIGH_CONTRAST_EVERY;
    assert_eq!(
        switch_high_contrast(&mut run, false),
        (Some(false), Some(false)),
        "off over a High Contrast color_scheme is remembered too"
    );
}

#[test]
fn the_high_contrast_switch_changes_at_most_once_a_second() {
    let mut run = Run::booted();
    assert_eq!(
        switch_high_contrast(&mut run, true),
        (Some(true), Some(true))
    );
    run.now += HIGH_CONTRAST_EVERY - Duration::from_millis(1);
    assert_eq!(
        run.greeter(GreeterRequest::HighContrast { on: false }),
        vec![dropped_high_contrast()],
        "dropped"
    );
    assert_eq!(run.greeting().high_contrast, Some(true));
    run.now += Duration::from_millis(1);
    assert_eq!(switch_high_contrast(&mut run, false), (None, None));
}

fn dropped_high_contrast() -> Effect {
    Effect::Log(
        log::Level::Warn,
        "login screen: High Contrast switch dropped, too soon after the last".into(),
    )
}

#[test]
fn only_the_first_dropped_high_contrast_request_after_a_change_is_logged() {
    let mut run = Run::booted();
    switch_high_contrast(&mut run, true);
    assert_eq!(
        run.greeter(GreeterRequest::HighContrast { on: false }),
        vec![dropped_high_contrast()]
    );
    for _ in 0..3 {
        assert_eq!(
            run.greeter(GreeterRequest::HighContrast { on: false }),
            vec![],
            "a further drop in the same window logs nothing"
        );
    }
    run.now += HIGH_CONTRAST_EVERY;
    switch_high_contrast(&mut run, false);
    assert_eq!(
        run.greeter(GreeterRequest::HighContrast { on: true }),
        vec![dropped_high_contrast()],
        "the next change starts a new window"
    );
}

#[test]
fn the_remembered_high_contrast_switch_greets_beside_the_login_tomls_scheme() {
    let config = LoginConfig {
        color_scheme: Some("Brick".into()),
        ..LoginConfig::default()
    };
    let remembered = Remembered {
        high_contrast: Some(true),
        ..Remembered::default()
    };
    let g = Run::up(config, remembered).greeting();
    assert_eq!(
        (g.color_scheme.as_deref(), g.high_contrast),
        (Some("Brick"), Some(true))
    );
}

#[test]
fn only_the_running_greeter_switches_high_contrast() {
    let mut run = Run::booted();
    let other = WorkerId(99);
    let effects = run.on(Input::GreeterRequest(
        other,
        GreeterRequest::HighContrast { on: true },
    ));
    assert_eq!(effects, vec![]);
    assert_eq!(run.greeting().high_contrast, None);
}

#[test]
fn a_huge_user_list_still_encodes_and_names_no_recent_user_cut_from_it() {
    let last = Remembered {
        last_user: Some(format!("user{}", MAX_USERS - 1)),
        ..Remembered::default()
    };
    let mut run = Run::up(LoginConfig::default(), last);
    run.world.users = (0..5000)
        .map(|n| UserEntry {
            real_name: "\u{1}".repeat(400),
            picture: Some(format!("/var/lib/AccountsService/icons/user{n}").into()),
            ..user(&format!("user{n}"))
        })
        .collect();
    let greeting = run.greeting();
    assert!(!greeting.users.is_empty(), "some users still fit");
    assert!(
        greeting.users.len() <= MAX_USERS,
        "{}",
        greeting.users.len()
    );
    let last = format!("user{}", MAX_USERS - 1);
    assert!(
        !greeting.users.iter().any(|u| u.name == last),
        "{last} is cut"
    );
    assert_eq!(greeting.recent_user, None, "{last} has no tile");
    let frame = encode(&GreeterReply::Greeting(greeting)).expect("the greeting fits one frame");
    assert!(frame.len() <= 4 + MAX_FRAME);
}

#[test]
fn a_login_for_a_new_user_starts_a_session_on_the_lowest_free_vt() {
    let mut run = Run::booted();
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Login, "anna"));
    assert_eq!(
        run.worker(2, secret("Password:")),
        reply(GreeterReply::AuthMessage {
            kind: AuthKind::Secret,
            text: "Password:".into(),
        })
    );
    assert_eq!(
        run.greeter(answer("hunter2")),
        vec![Effect::ToWorker {
            worker: WorkerId(2),
            msg: ToWorker::Answer(Some(Zeroizing::new("hunter2".into()))),
        }]
    );
    assert_eq!(
        run.worker(2, authed("anna", 1000)),
        reply(GreeterReply::Success)
    );
    assert_eq!(run.greeter(GreeterRequest::StartSession), start_on(2, 7));
    assert_eq!(
        run.worker(2, started("c2", 1000)),
        vec![
            Effect::Reply(GreeterReply::Success),
            Effect::Remember(Remembered {
                last_user: Some("anna".into()),
                last_interface: None,
                last_outputs: Vec::new(),
                high_contrast: None,
            }),
        ]
    );
    assert_eq!(
        run.exited(1),
        vec![],
        "the leaving greeter is not respawned"
    );

    assert_eq!(
        run.session("c2", SessionRequest::SwitchUser),
        greeter_spawn(3)
    );
    assert_eq!(run.exited(3), greeter_spawn(4));
    assert_eq!(
        run.exited(4),
        greeter_spawn(5),
        "the leaving greeter's exit counted no failure"
    );
}

#[test]
fn a_login_whose_account_has_a_session_resumes_it_without_starting_one() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7()]);
    assert_eq!(
        run.session("c1", SessionRequest::SwitchUser),
        greeter_spawn(1)
    );
    assert_eq!(run.greeter(create("Anna")), spawn(2, Mode::Login, "Anna"));
    assert_eq!(
        run.worker(2, authed("anna", 1000)),
        vec![
            Effect::Kill(WorkerId(2)),
            Effect::Reply(GreeterReply::Success)
        ],
        "uid 1000 already has session c1"
    );
    assert_eq!(run.greeter(GreeterRequest::StartSession), unlock("c1", 1));
    assert_eq!(run.exited(2), vec![]);
    assert_eq!(
        run.on(Input::Unlocked { id: "c1".into() }),
        resumed(7, "anna")
    );
    assert_eq!(run.exited(1), vec![], "the greeter left");
}

#[test]
fn switch_user_brings_a_login_screen_that_opens_on_the_users() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7()]);
    assert_eq!(
        run.session("c1", SessionRequest::SwitchUser),
        greeter_spawn(1)
    );
    assert_eq!(run.greeting().notice, Some(Notice::SwitchUser));
    assert_eq!(run.greeting().notice, None, "only the screen it brought");
}

#[test]
fn the_greeting_names_no_last_user_while_their_session_runs_but_names_the_recent_one() {
    let anna = Remembered {
        last_user: Some("anna".into()),
        last_interface: None,
        last_outputs: Vec::new(),
        high_contrast: None,
    };
    let mut run = Run::anna_switched(anna);
    let named = |g: Greeting| (g.last_user, g.recent_user);
    assert_eq!(
        named(run.greeting()),
        (None, Some("anna".into())),
        "anna switched away"
    );
    run.on(Input::SessionRemoved {
        id: "c1".into(),
        seat_active: Ok(None),
    });
    assert_eq!(
        named(run.greeting()),
        (Some("anna".into()), Some("anna".into())),
        "anna logged off"
    );
}

#[test]
fn a_session_logind_reports_locked_is_noted_locked() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.on(Input::LockedHint {
        id: "c1".into(),
        locked: true,
    });
    run.recover(vec![anna_on_7()]);
    run.session("c1", SessionRequest::SwitchUser);
    let note = |run: &mut Run| run.greeting().users[0].note;
    assert_eq!(
        note(&mut run),
        Some(Note::Locked),
        "reported before it joined"
    );
    let greeted = run.on(Input::LockedHint {
        id: "c1".into(),
        locked: false,
    });
    assert!(
        greeted.iter().any(|e| matches!(e,
            Effect::Reply(GreeterReply::Greeting(g)) if g.users[0].note == Some(Note::LoggedOn))),
        "the running screen hears it: {greeted:?}"
    );
}

#[test]
fn the_table_keeps_the_name_pam_resolved() {
    let mut run = Run::booted();
    run.greeter(create("ANNA"));
    assert_eq!(
        run.worker(2, authed("anna", 1000)),
        reply(GreeterReply::Success)
    );
    run.greeter(GreeterRequest::StartSession);
    assert_eq!(
        run.worker(2, started("c2", 1000)),
        vec![
            Effect::Reply(GreeterReply::Success),
            Effect::Remember(Remembered {
                last_user: Some("anna".into()),
                last_interface: None,
                last_outputs: Vec::new(),
                high_contrast: None,
            }),
        ]
    );
    let notes: Vec<_> = run.greeting().users.iter().map(|u| u.note).collect();
    assert_eq!(notes, [Some(Note::LoggedOn), None]);
    assert_eq!(run.greeter(create("anna")), spawn(3, Mode::Reauth, "anna"));
}

#[test]
fn a_reauth_that_resolves_to_an_account_without_a_session_unlocks_nothing() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7()]);
    run.session("c1", SessionRequest::SwitchUser);
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Reauth, "anna"));
    assert_eq!(
        run.worker(2, authed("bert", 1001)),
        reply(error(ErrorKind::Failed, NO_SESSION))
    );
    let effects = run.greeter(GreeterRequest::StartSession);
    assert!(is_refused(&effects), "{effects:?}");
    assert_eq!(run.exited(2), vec![]);
}

#[test]
fn a_resume_remembers_its_user_as_the_last_one() {
    let bert = Remembered {
        last_user: Some("bert".into()),
        last_interface: None,
        last_outputs: Vec::new(),
        high_contrast: None,
    };
    let mut run = Run::anna_switched(bert);
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    let effects = run.on(Input::Unlocked { id: "c1".into() });
    let anna = Remembered {
        last_user: Some("anna".into()),
        last_interface: None,
        last_outputs: Vec::new(),
        high_contrast: None,
    };
    assert!(
        effects.contains(&Effect::Remember(anna)),
        "anna is the last user once her session ends: {effects:?}"
    );
}

#[test]
fn a_login_for_a_user_with_a_session_unlocks_and_switches_to_it() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7()]);
    assert_eq!(
        run.session("c1", SessionRequest::SwitchUser),
        greeter_spawn(1)
    );

    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Reauth, "anna"));
    run.worker(2, secret("Password:"));
    run.greeter(answer("hunter2"));
    assert_eq!(
        run.worker(2, authed("anna", 1000)),
        reply(GreeterReply::Success)
    );
    assert_eq!(run.exited(2), vec![]);
    assert_eq!(run.greeter(GreeterRequest::StartSession), unlock("c1", 1));
    assert_eq!(
        run.on(Input::Unlocked { id: "c1".into() }),
        resumed(7, "anna")
    );
    assert_eq!(run.on(Input::Timer(Timer::UnlockAck(1))), vec![]);
    assert_eq!(run.exited(1), vec![], "the greeter left after the resume");

    assert_eq!(
        run.session("c1", SessionRequest::SwitchUser),
        greeter_spawn(3)
    );
    assert_eq!(run.greeter(create("anna")), spawn(4, Mode::Reauth, "anna"));
    run.worker(4, authed("anna", 1000));
    assert_eq!(run.greeter(GreeterRequest::StartSession), unlock("c1", 2));
    assert_eq!(
        run.on(Input::Timer(Timer::UnlockAck(1))),
        vec![],
        "the first resume's timer is stale"
    );
    let effects = run.on(Input::Timer(Timer::UnlockAck(2)));
    assert!(
        matches!(
            effects.as_slice(),
            [
                Effect::Log(..),
                Effect::SwitchTo(7),
                Effect::Reply(GreeterReply::Success)
            ]
        ),
        "{effects:?}"
    );
    assert_eq!(run.on(Input::Unlocked { id: "c1".into() }), vec![]);
}

#[test]
fn a_wrong_password_reports_an_auth_error_and_the_greeter_can_retry() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, secret("Password:"));
    run.greeter(answer("wrong"));
    assert_eq!(
        run.worker(
            2,
            FromWorker::Failed {
                kind: ErrorKind::Auth,
                text: "Authentication failure".into(),
            }
        ),
        reply(error(ErrorKind::Auth, "Authentication failure"))
    );
    assert_eq!(run.exited(2), vec![]);
    assert_eq!(run.greeter(create("anna")), spawn(3, Mode::Login, "anna"));
}

/// Worker `w`'s login of `user` with a wrong password, to its exit.
fn fail_login(run: &mut Run, w: u32, user: &str) {
    assert_eq!(run.greeter(create(user)), spawn(w, Mode::Login, user));
    run.worker(w, secret("Password:"));
    run.greeter(answer("wrong"));
    run.worker(
        w,
        FromWorker::Failed {
            kind: ErrorKind::Auth,
            text: "Authentication failure".into(),
        },
    );
    run.exited(w);
}

fn wait_reply(kind: ErrorKind, text: &str) -> Vec<Effect> {
    reply(error(kind, text))
}

#[test]
fn an_account_backs_off_after_three_failed_answers_until_its_password_passes() {
    let mut run = Run::booted();
    for w in 2..=4 {
        fail_login(&mut run, w, "anna");
    }
    let backoff = wait_reply(ErrorKind::Backoff, BACKING_OFF);
    assert_eq!(run.greeter(create("anna")), backoff);
    assert_eq!(run.greeter(create("Anna")), backoff, "names fold case");
    run.now += Duration::from_secs(2);
    assert_eq!(run.greeter(create("anna")), spawn(5, Mode::Login, "anna"));
    run.worker(5, secret("Password:"));
    run.greeter(answer("right"));
    assert_eq!(
        run.worker(5, authed("anna", 1000)),
        reply(GreeterReply::Success)
    );
    run.greeter(GreeterRequest::CancelSession);
    for w in 6..=7 {
        fail_login(&mut run, w, "anna");
    }
    assert_eq!(
        run.greeter(create("anna")),
        spawn(8, Mode::Login, "anna"),
        "a passed password clears the failures before it"
    );
}

#[test]
fn choosing_a_new_password_counts_no_tries_once_the_old_one_was_right() {
    let mut run = Run::booted();
    fail_login(&mut run, 2, "anna");
    for w in 3..=8 {
        assert_eq!(run.greeter(create("anna")), spawn(w, Mode::Login, "anna"));
        run.worker(w, secret("Password:"));
        run.greeter(answer("right"));
        assert_eq!(run.worker(w, FromWorker::Changing), []);
        for asked in ["Current password:", "New password:", "Retype new password:"] {
            run.worker(w, secret(asked));
            run.greeter(answer("a typo"));
        }
        run.worker(
            w,
            FromWorker::Failed {
                kind: ErrorKind::Account,
                text: "Authentication token manipulation error".into(),
            },
        );
        run.exited(w);
    }
    // The next account's wrong passwords still count.
    for w in 9..=11 {
        fail_login(&mut run, w, "bert");
    }
    assert_eq!(
        run.greeter(create("bert")),
        wait_reply(ErrorKind::Backoff, BACKING_OFF)
    );
}

#[test]
fn another_accounts_passed_password_leaves_an_accounts_failures() {
    let mut run = Run::booted();
    for w in 2..=3 {
        fail_login(&mut run, w, "anna");
    }
    assert_eq!(run.greeter(create("bert")), spawn(4, Mode::Login, "bert"));
    run.worker(4, secret("Password:"));
    run.greeter(answer("bert's own"));
    run.worker(4, authed("bert", 1001));
    run.greeter(GreeterRequest::CancelSession);
    fail_login(&mut run, 5, "anna");
    assert_eq!(
        run.greeter(create("anna")),
        wait_reply(ErrorKind::Backoff, BACKING_OFF)
    );
}

#[test]
fn every_name_of_an_account_counts_toward_its_back_off() {
    let mut run = Run::booted();
    run.resolve = Some(|name| match name {
        "anna" | "anna@corp.example" | "CORP\\anna" => Some(1000),
        _ => None,
    });
    fail_login(&mut run, 2, "anna");
    fail_login(&mut run, 3, "anna@corp.example");
    fail_login(&mut run, 4, "CORP\\anna");
    assert_eq!(
        run.greeter(create("anna")),
        wait_reply(ErrorKind::Backoff, BACKING_OFF)
    );
    assert_eq!(run.greeter(create("bert")), spawn(5, Mode::Login, "bert"));
}

#[test]
fn a_name_whose_look_up_never_answers_holds_only_its_own_login() {
    let mut run = Run::booted();
    run.resolve = None;
    let asked = run.greeter(create("anna"));
    let [Effect::ResolveName { id, name }] = &asked[..] else {
        panic!("one ResolveName, got {asked:?}");
    };
    assert_eq!(name, "anna");
    let id = *id;
    assert!(matches!(
        &run.greeter(GreeterRequest::Hello)[..],
        [Effect::Reply(GreeterReply::Greeting(_))]
    ));
    assert_eq!(run.greeter(create("bert")), vec![refused(BUSY)]);
    assert_eq!(
        run.on(Input::Resolved {
            id,
            uid: None,
            failed: true
        }),
        spawn(2, Mode::Login, "anna"),
        "the runtime's timeout answers with no uid, and the name stands as typed"
    );
    assert_eq!(
        run.on(Input::Resolved {
            id,
            uid: Some(1000),
            failed: false
        }),
        vec![],
        "a late answer finds nothing waiting"
    );
}

#[test]
fn a_login_cancelled_while_its_name_resolves_never_opens() {
    let mut run = Run::booted();
    run.resolve = None;
    let asked = run.greeter(create("anna"));
    let [Effect::ResolveName { id, .. }] = asked[..] else {
        panic!("one ResolveName, got {asked:?}");
    };
    assert_eq!(
        run.greeter(GreeterRequest::CancelSession),
        reply(GreeterReply::Success)
    );
    let late = Input::Resolved {
        id,
        uid: None,
        failed: false,
    };
    assert_eq!(run.on(late), vec![]);
}

/// A login screen greeted under `config` with an account for each (user name, full name) in
/// `people`, all known to the user database, as are root and the unlisted `daemon`.
fn greeted_with(config: LoginConfig, people: &[(&str, &str)]) -> Run {
    let mut run = Run::up(config, Remembered::default());
    run.resolve = Some(|name| match name {
        "root" => Some(0),
        "daemon" => Some(2),
        "mia" => Some(1000),
        "mia2" => Some(1001),
        "leo" => Some(1002),
        _ => None,
    });
    run.world.users = (people.iter())
        .map(|(name, real_name)| UserEntry {
            real_name: (*real_name).into(),
            ..user(name)
        })
        .collect();
    run.greeting();
    run
}

#[test]
fn a_full_name_logs_its_account_on_whatever_its_case_and_end_spaces() {
    for typed in ["Mia Kovacs", "mia KOVACS", "  Mia Kovacs "] {
        let mut run = greeted_with(LoginConfig::default(), &[("mia", "Mia Kovacs")]);
        assert_eq!(
            run.greeter(create(typed)),
            spawn(2, Mode::Login, "mia"),
            "{typed:?}"
        );
    }
    for typed in ["Mia", "Mia  Kovacs", "Kovacs", "", " "] {
        let mut run = greeted_with(LoginConfig::default(), &[("mia", "Mia Kovacs")]);
        assert_eq!(
            run.greeter(create(typed)),
            spawn(2, Mode::Login, typed),
            "{typed:?} is not the whole name"
        );
    }
}

#[test]
fn a_user_name_wins_over_the_same_full_name_even_when_its_account_is_not_listed() {
    let people = [("mia", "leo"), ("leo", "Leo Kovacs"), ("mia2", "daemon")];
    let mut run = greeted_with(LoginConfig::default(), &people);
    assert_eq!(run.greeter(create("leo")), spawn(2, Mode::Login, "leo"));
    let mut run = greeted_with(LoginConfig::default(), &people);
    assert_eq!(
        run.greeter(create("daemon")),
        spawn(2, Mode::Login, "daemon")
    );
}

#[test]
fn a_full_name_that_is_another_accounts_user_name_in_any_case_logs_neither_on() {
    let people = [("mia", "leo"), ("leo", "Leo Kovacs")];
    for people in [people, [people[1], people[0]]] {
        for typed in ["LEO", "Leo", " leo ", "leo "] {
            let mut run = greeted_with(LoginConfig::default(), &people);
            assert_eq!(
                run.greeter(create(typed)),
                spawn(2, Mode::Login, typed),
                "{typed:?} is not mia"
            );
        }
        let mut run = greeted_with(LoginConfig::default(), &people);
        assert_eq!(
            run.greeter(create("leo kovacs")),
            spawn(2, Mode::Login, "leo")
        );
    }
    let mut run = greeted_with(LoginConfig::default(), &[("leo", "Leo"), ("mia", "mia")]);
    assert_eq!(
        run.greeter(create("LEO")),
        spawn(2, Mode::Login, "leo"),
        "the account's own full name"
    );
}

#[test]
fn a_full_name_two_accounts_share_logs_neither_on() {
    let people = [("mia", "Mia Kovacs"), ("mia2", "MIA KOVACS")];
    let mut run = greeted_with(LoginConfig::default(), &people);
    assert_eq!(
        run.greeter(create("Mia Kovacs")),
        spawn(2, Mode::Login, "Mia Kovacs")
    );
    let mut run = greeted_with(LoginConfig::default(), &people);
    assert_eq!(run.greeter(create("mia2")), spawn(2, Mode::Login, "mia2"));
}

#[test]
fn a_full_name_shared_with_an_account_past_the_listed_ones_logs_neither_on() {
    let mut people = vec![("mia", "Mia Kovacs")];
    people.extend([("leo", "Leo Kovacs"); MAX_USERS - 1]);
    people.push(("mia2", "Mia Kovacs"));
    let mut run = greeted_with(LoginConfig::default(), &people);
    assert_eq!(
        run.greeter(create("Mia Kovacs")),
        spawn(2, Mode::Login, "Mia Kovacs")
    );
    people.pop();
    people.push(("mia2", "Mia Second"));
    let mut run = greeted_with(LoginConfig::default(), &people);
    assert_eq!(
        run.greeter(create("Mia Kovacs")),
        spawn(2, Mode::Login, "mia")
    );
    let mut run = greeted_with(LoginConfig::default(), &people);
    assert_eq!(
        run.greeter(create("Mia Second")),
        spawn(2, Mode::Login, "Mia Second"),
        "no login screen lists it"
    );
}

#[test]
fn an_account_without_a_full_name_is_no_full_name_of_its_own() {
    let mut run = greeted_with(LoginConfig::default(), &[("mia", "mia")]);
    assert_eq!(run.greeter(create("MIA")), spawn(2, Mode::Login, "MIA"));
}

#[test]
fn no_full_name_is_taken_while_the_accounts_are_not_shown() {
    let hidden = LoginConfig {
        show_users: false,
        ..LoginConfig::default()
    };
    let mut run = greeted_with(hidden, &[("mia", "Mia Kovacs")]);
    assert_eq!(
        run.greeter(create("Mia Kovacs")),
        spawn(2, Mode::Login, "Mia Kovacs")
    );
    let mut run = greeted_with(LoginConfig::default(), &[("mia", "Mia Kovacs")]);
    run.d.config.login.show_users = false;
    assert_eq!(
        run.greeter(create("Mia Kovacs"))[..2],
        spawn(2, Mode::Login, "Mia Kovacs"),
        "turned off since the greeting"
    );
}

#[test]
fn only_classic_takes_a_full_name() {
    for interface in [Interface::Blue, Interface::Glass] {
        let config = LoginConfig {
            interface: Some(interface),
            ..LoginConfig::default()
        };
        let mut run = greeted_with(config, &[("mia", "Mia Kovacs")]);
        assert_eq!(
            run.greeter(create("Mia Kovacs")),
            spawn(2, Mode::Login, "Mia Kovacs")
        );
    }
}

#[test]
fn a_failed_look_up_takes_the_name_as_typed() {
    let mut run = greeted_with(LoginConfig::default(), &[("mia", "Mia Kovacs")]);
    run.resolve = None;
    let asked = run.greeter(create("Mia Kovacs"));
    let [Effect::ResolveName { id, .. }] = asked[..] else {
        panic!("one ResolveName, got {asked:?}");
    };
    let failed = Input::Resolved {
        id,
        uid: None,
        failed: true,
    };
    assert_eq!(run.on(failed), spawn(2, Mode::Login, "Mia Kovacs"));
}

#[test]
fn an_account_gone_since_the_greeting_is_looked_up_by_its_full_name_once() {
    let mut run = greeted_with(LoginConfig::default(), &[("ada", "Ada")]);
    assert_eq!(run.greeter(create("Ada")), spawn(2, Mode::Login, "ada"));
}

#[test]
fn a_wrong_password_under_a_full_name_reads_as_under_an_unknown_name_and_counts_for_the_account() {
    let failed = |run: &mut Run, w: u32, typed: &str| {
        run.greeter(create(typed));
        run.worker(w, secret("Password:"));
        run.greeter(answer("wrong"));
        let told = run.worker(
            w,
            FromWorker::Failed {
                kind: ErrorKind::Auth,
                text: "Authentication failure".into(),
            },
        );
        run.exited(w);
        told
    };
    let people = [("mia", "Mia Kovacs")];
    let mut run = greeted_with(LoginConfig::default(), &people);
    let unknown = failed(&mut run, 2, "Nobody Here");
    assert_eq!(failed(&mut run, 3, "Mia Kovacs"), unknown);
    assert_eq!(failed(&mut run, 4, "mia"), unknown);
    assert_eq!(failed(&mut run, 5, "mia kovacs"), unknown);
    for typed in ["mia", "Mia Kovacs"] {
        assert_eq!(
            run.greeter(create(typed)),
            wait_reply(ErrorKind::Backoff, BACKING_OFF),
            "{typed:?} is the same account, three failures in"
        );
    }
}

#[test]
fn an_administrators_full_name_answers_the_power_box() {
    let mut run = greeted_with(LoginConfig::default(), &[("mia", "Mia Kovacs")]);
    let power_as = GreeterRequest::PowerAs {
        action: PowerAction::PowerOff,
        user: "Mia Kovacs".into(),
    };
    assert_eq!(run.greeter(power_as)[0], spawn(2, Mode::Check, "mia")[0]);
}

#[test]
fn a_name_over_256_bytes_fails_before_pam_and_counts() {
    let mut run = Run::booted();
    let long = "a".repeat(MAX_NAME + 1);
    assert_eq!(
        run.greeter(create(&long)),
        wait_reply(ErrorKind::Auth, NAME_TOO_LONG)
    );
    let power_as = GreeterRequest::PowerAs {
        action: PowerAction::PowerOff,
        user: long,
    };
    assert_eq!(
        run.greeter(power_as),
        wait_reply(ErrorKind::Auth, NAME_TOO_LONG)
    );
    assert_eq!(run.d.console_throttle.failures(ConsoleKey::TooLong), 2);
    let longest = "a".repeat(MAX_NAME);
    assert_eq!(
        run.greeter(create(&longest)),
        spawn(2, Mode::Login, &longest)
    );
}

#[test]
fn a_flood_of_new_names_leaves_a_backing_off_accounts_failures() {
    let mut run = Run::booted();
    for w in 2..=4 {
        fail_login(&mut run, w, "anna");
    }
    for i in 0..CONSOLE_KEYS as u32 {
        run.now += Duration::from_millis(1);
        fail_login(&mut run, 5 + i, &format!("guest{i}"));
    }
    assert_eq!(
        run.greeter(create("anna")),
        wait_reply(ErrorKind::Backoff, BACKING_OFF)
    );
    assert_eq!(
        run.d
            .console_throttle
            .failures(ConsoleKey::Name("guest0".into())),
        0
    );
}

#[test]
fn a_login_cancelled_during_its_check_holds_the_next_for_the_refuse_delay() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, secret("Password:"));
    run.greeter(answer("guess"));
    run.now += Duration::from_millis(300);
    run.greeter(GreeterRequest::CancelSession);
    run.exited(2);
    let held = wait_reply(ErrorKind::Checking, STILL_CHECKING);
    assert_eq!(
        run.greeter(create("bert")),
        held,
        "the worker's exit does not end the hold"
    );
    let power_as = GreeterRequest::PowerAs {
        action: PowerAction::PowerOff,
        user: "bert".into(),
    };
    assert_eq!(run.greeter(power_as), held);
    run.now += REFUSE_DELAY - Duration::from_millis(300);
    assert_eq!(
        run.greeter(create("bert")),
        spawn(3, Mode::Login, "bert"),
        "REFUSE_DELAY after the answer"
    );
}

#[test]
fn every_prompt_gets_one_answer() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    for kind in [AuthKind::Info, AuthKind::Error] {
        assert_eq!(
            run.worker(
                2,
                FromWorker::Prompt {
                    kind,
                    text: "Your password expires soon".into(),
                }
            ),
            reply(GreeterReply::AuthMessage {
                kind,
                text: "Your password expires soon".into(),
            })
        );
        assert_eq!(
            run.greeter(GreeterRequest::PostAuthResponse { response: None }),
            vec![Effect::ToWorker {
                worker: WorkerId(2),
                msg: ToWorker::Answer(None),
            }]
        );
    }
    assert!(
        is_refused(&run.greeter(GreeterRequest::PostAuthResponse { response: None })),
        "no second answer to one prompt"
    );
    assert_eq!(
        run.worker(1, secret("Password:")),
        vec![Effect::ToWorker {
            worker: GREETER,
            msg: ToWorker::Answer(None),
        }],
        "the greeter's worker has nobody to ask"
    );
}

#[test]
fn greeter_gone_mid_conversation_kills_the_worker() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, secret("Password:"));
    assert_eq!(
        run.greeter_gone(),
        vec![Effect::Kill(WorkerId(2)), Effect::Kill(GREETER)]
    );
    assert_eq!(run.worker(2, secret("Password:")), vec![]);
    assert_eq!(run.exited(2), vec![]);
    assert_eq!(run.exited(1), greeter_spawn(3));
    assert_eq!(run.greeter(create("anna")), spawn(4, Mode::Login, "anna"));
    run.greeter_gone();
    assert_eq!(run.exited(3), greeter_spawn(5));
    assert_eq!(
        run.exited(5)[0],
        Effect::SwitchTo(2),
        "the first death counted"
    );
}

#[test]
fn three_greeter_exits_in_a_row_switch_to_the_text_login_vt() {
    let mut run = Run::booted();
    assert_eq!(run.exited(1), greeter_spawn(2));
    assert_eq!(run.exited(2), greeter_spawn(3));
    let effects = run.exited(3);
    assert!(
        matches!(effects.as_slice(), [Effect::SwitchTo(2), Effect::Log(..)]),
        "{effects:?}"
    );
    assert_eq!(
        run.removed("c3", None),
        vec![],
        "the last greeter's session ending leaves the text login on screen"
    );
}

#[test]
fn a_session_ending_while_active_brings_the_greeter_back() {
    let mut run = Run::booted();
    run.log_in(2, "anna", 1000, "c2", 7);
    run.exited(1);
    run.now += EARLY_END * 2;
    assert_eq!(run.removed("c2", None), greeter_spawn(3));
    assert_eq!(run.exited(2), vec![Effect::Disallocate(7)]);

    run.log_in(4, "anna", 1000, "c4", 7);
    run.exited(3);
    assert_eq!(
        run.session("c4", SessionRequest::SwitchUser),
        greeter_spawn(5)
    );
    run.log_in(6, "bert", 1001, "c6", 8);
    run.exited(5);
    run.now += EARLY_END * 2;
    assert_eq!(run.removed("c4", Some("c6")), vec![]);
    assert_eq!(run.exited(4), vec![Effect::Disallocate(7)]);
}

/// anna's session on VT 7 ended while seat0 showed a text login on VT 3.
fn text_login_left_on_screen() -> Run {
    let mut run = Run::booted();
    run.log_in(2, "anna", 1000, "c2", 7);
    run.exited(1);
    run.shows("tty3-session", 3);
    assert_eq!(
        run.removed("c2", Some("tty3-session")),
        vec![],
        "the text login on screen keeps the console"
    );
    assert_eq!(run.exited(2), vec![Effect::Disallocate(7)]);
    run
}

#[test]
fn the_text_login_seat0_shows_ending_brings_the_greeter() {
    let mut run = text_login_left_on_screen();
    assert!(run.d.acts_on_removal("tty3-session"));
    assert!(!run.d.acts_on_removal("ssh-session"));
    run.shows("tty4-session", 4);
    assert_eq!(
        run.removed("tty3-session", Some("tty4-session")),
        vec![],
        "a text login seat0 no longer shows"
    );
    assert_eq!(run.removed("tty4-session", None), greeter_spawn(3));
}

#[test]
fn an_unrelated_session_ending_leaves_a_getty_on_screen() {
    let mut run = text_login_left_on_screen();
    run.world.active_vt = 4;
    assert_eq!(
        run.removed("ssh-session", None),
        vec![],
        "another user's ssh logout"
    );
    assert_eq!(
        run.removed("tty3-session", None),
        vec![],
        "the console moved to the getty on VT 4"
    );
}

#[test]
fn the_text_login_seat0_shows_closing_brings_the_greeter_once() {
    let mut run = text_login_left_on_screen();
    assert_eq!(
        run.closed("tty3-session", Some("tty3-session")),
        greeter_spawn(3)
    );
    assert_eq!(run.removed("tty3-session", None), vec![]);
}

#[test]
fn a_closed_session_seat0_no_longer_shows_changes_nothing() {
    let mut run = text_login_left_on_screen();
    assert_eq!(
        run.closed("tty4-session", None),
        vec![],
        "not the session on screen"
    );
    assert_eq!(
        run.closed("tty3-session", Some("tty4-session")),
        vec![],
        "another login took the seat"
    );

    let mut run = text_login_left_on_screen();
    run.world.active_vt = 4;
    assert_eq!(
        run.closed("tty3-session", None),
        vec![],
        "the console moved on"
    );
}

#[test]
fn a_session_seat0_showed_acts_once_on_its_close_or_removal() {
    let mut run = text_login_left_on_screen();
    run.world.active_vt = 4;
    assert_eq!(run.closed("tty3-session", None), vec![]);
    run.world.active_vt = 3;
    assert!(!run.d.acts_on_removal("tty3-session"));
    assert_eq!(
        run.removed("tty3-session", None),
        vec![],
        "a fresh getty on VT 3 keeps the console"
    );
}

#[test]
fn a_failed_read_of_seat0_leaves_the_console_alone() {
    let mut run = text_login_left_on_screen();
    let closed = Input::SessionClosed {
        id: "tty3-session".into(),
        seat_active: Err(SeatUnread),
    };
    assert_eq!(run.on(closed), vec![]);

    let mut run = text_login_left_on_screen();
    let removed = Input::SessionRemoved {
        id: "tty3-session".into(),
        seat_active: Err(SeatUnread),
    };
    assert_eq!(run.on(removed), vec![]);
}

#[test]
fn a_session_seat0_shows_on_no_vt_never_brings_the_greeter() {
    let mut run = text_login_left_on_screen();
    run.shows("seat-session", 0);
    assert_eq!(run.removed("seat-session", None), vec![]);
    let mut run = text_login_left_on_screen();
    run.shows("seat-session", 0);
    assert_eq!(run.closed("seat-session", None), vec![]);
}

#[test]
fn a_close_while_a_login_starts_brings_no_second_login_screen() {
    let mut run = text_login_left_on_screen();
    assert_eq!(run.on(Input::ConsoleOnGreeterVt), greeter_spawn(3));
    run.greeter(create("bert"));
    run.worker(4, authed("bert", 1001));
    run.greeter(GreeterRequest::StartSession);
    run.exited(3);
    assert!(run.d.start_in_flight());
    assert_eq!(run.closed("tty3-session", Some("tty3-session")), vec![]);
}

#[test]
fn the_seat_is_not_idle_while_an_autologin_a_console_start_or_an_orphan_is_pending() {
    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    run.recover(vec![]);
    run.start();
    assert!(!run.d.seat_idle(), "autologin pending");

    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    run.exited(1);
    assert!(!run.d.seat_idle(), "a console login starting");

    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    let orphan = logind(
        "c5",
        GREETER_USER,
        960,
        1,
        "greeter",
        "reprise-login-greeter",
    );
    run.d.recover(vec![orphan], Some("tty2-session"));
    assert_eq!(run.start(), vec![]);
    assert!(!run.d.seat_idle(), "an orphan pending");
    run.shows("tty2-session", 2);
    assert_eq!(run.removed("tty2-session", None), vec![]);
}

#[test]
fn a_table_of_background_sessions_still_brings_the_greeter() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    let remote = logind("c4", "bert", 1001, 8, "user", Mode::Remote.service());
    run.d.recover(vec![remote], Some("tty3-session"));
    assert_eq!(run.start(), vec![]);
    run.shows("tty3-session", 3);
    assert_eq!(run.removed("tty3-session", None), greeter_spawn(1));
}

#[test]
fn a_login_screen_brought_back_while_running_is_greeted_afresh() {
    let mut run = Run::anna_switched(Remembered::default());
    assert_eq!(run.greeting().users[0].note, Some(Note::LoggedOn));
    let effects = run.removed("c1", None);
    match effects.as_slice() {
        [
            Effect::Disallocate(7),
            Effect::SwitchTo(1),
            Effect::Reply(GreeterReply::Greeting(g)),
        ] => {
            assert_eq!(g.users[0].note, None, "anna logged off");
        }
        other => panic!("the screen comes forward with a fresh Greeting, got {other:?}"),
    }
}

#[test]
fn a_session_ending_soon_after_start_shows_a_notice() {
    let mut run = Run::booted();
    run.log_in(2, "anna", 1000, "c2", 7);
    run.exited(1);
    run.now += EARLY_END / 2;
    assert_eq!(run.removed("c2", None), greeter_spawn(3));
    assert_eq!(run.greeting().notice, Some(Notice::SessionEndedEarly));
    assert_eq!(run.greeting().notice, None, "the notice shows once");
}

#[test]
fn a_session_that_fails_to_start_returns_to_the_login_screen() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    assert_eq!(
        regreeted(run.worker(
            2,
            FromWorker::Failed {
                kind: ErrorKind::Failed,
                text: "no session id".into(),
            }
        )),
        vec![
            Effect::Reply(error(ErrorKind::Failed, "no session id")),
            Effect::SwitchTo(1),
        ]
    );
    assert_eq!(run.greeter(create("anna")), spawn(3, Mode::Login, "anna"));
}

#[test]
fn switch_user_from_a_session_starts_the_greeter() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7()]);
    assert_eq!(run.start(), vec![]);
    assert_eq!(
        run.session("c1", SessionRequest::SwitchUser),
        greeter_spawn(1)
    );
    assert_eq!(
        regreeted(run.session("c1", SessionRequest::SwitchUser)),
        vec![Effect::SwitchTo(1)]
    );
}

#[test]
fn switch_user_from_a_session_off_screen_is_ignored() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![
        anna_on_7(),
        logind("c2", "bert", 1001, 8, "user", "reprise-login"),
    ]);
    assert_eq!(run.start(), vec![]);
    for seat_active in [Some("c2".to_string()), None] {
        let effects = run.on(Input::Session {
            id: "c1".into(),
            request: SessionRequest::SwitchUser,
            seat_active,
        });
        assert_eq!(effects, vec![]);
    }
    assert_eq!(
        run.session("c2", SessionRequest::SwitchUser),
        greeter_spawn(1)
    );
}

#[test]
fn a_removal_that_still_names_the_removed_session_active_brings_the_greeter() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7()]);
    assert_eq!(run.start(), vec![]);
    let effects = run.removed("c1", Some("c1"));
    assert_eq!(effects[0], Effect::Disallocate(7));
    assert_eq!(effects[1..], greeter_spawn(1)[..]);
}

#[test]
fn power_with_no_session_powers_off_and_a_failure_is_logged() {
    let mut run = Run::booted();
    assert_eq!(
        run.greeter(GreeterRequest::Power {
            action: PowerAction::PowerOff,
        }),
        vec![Effect::Power(PowerAction::PowerOff)]
    );
    assert_eq!(
        run.on(Input::PowerDone(Err("masked".into()))),
        vec![
            Effect::Log(Level::Warn, "turning off or restarting: masked".into()),
            Effect::Reply(error(ErrorKind::Failed, POWER_FAILED)),
        ]
    );
}

#[test]
fn hello_from_a_session_remembers_its_interface() {
    let mut run = Run::anna_switched(Remembered::default());
    let hello = SessionRequest::Hello {
        interface: Interface::Glass,
    };
    assert_eq!(
        run.session("c1", hello.clone()),
        vec![Effect::Remember(Remembered {
            last_user: None,
            last_interface: Some(Interface::Glass),
            last_outputs: Vec::new(),
            high_contrast: None,
        })]
    );
    assert_eq!(run.session("c1", hello), vec![], "nothing changed");
    assert_eq!(run.greeting().interface, Interface::Glass);
}

#[test]
fn one_conversation_at_a_time() {
    let mut run = Run::booted();
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Login, "anna"));
    let effects = run.greeter(create("bert"));
    assert!(is_refused(&effects), "{effects:?}");
    assert_eq!(
        run.greeter(GreeterRequest::CancelSession),
        vec![
            Effect::Kill(WorkerId(2)),
            Effect::Reply(GreeterReply::Success)
        ]
    );
    assert_eq!(run.greeter(create("bert")), spawn(3, Mode::Login, "bert"));
}

#[test]
fn a_started_session_logind_does_not_list_as_the_workers_ends_the_login() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    run.world.login_sessions = vec![
        logind("c9", "bert", 1001, 8, "user", "reprise-login"),
        logind("c8", "anna", 1000, 9, "user", "reprise-login"),
    ];
    let reported = |id: &str| Input::Worker(WorkerId(2), started(id, 1000));
    let effects = run.on(reported("c9"));
    assert!(effects.contains(&Effect::Kill(WorkerId(2))), "{effects:?}");
    assert!(
        effects.contains(&Effect::Reply(error(ErrorKind::Failed, UNCONFIRMED))),
        "{effects:?}"
    );
    assert!(
        !(effects.iter())
            .any(|e| matches!(e, Effect::TerminateSession(_) | Effect::UnlockSession(_))),
        "another user's session is left alone: {effects:?}"
    );
    assert!(run.d.sessions.by_uid(1000).is_none());

    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    run.world.login_sessions = vec![logind("c8", "anna", 1000, 9, "user", "reprise-login")];
    let effects = run.on(reported("c8"));
    assert!(
        effects.contains(&Effect::Kill(WorkerId(2))),
        "the user's own session on another VT is no match: {effects:?}"
    );

    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    run.world.login_sessions = vec![logind("c9", "bert", 1001, 7, "user", "reprise-login")];
    let effects = run.on(Input::Worker(WorkerId(2), started("c9", 1001)));
    assert!(
        effects.contains(&Effect::Kill(WorkerId(2))),
        "the uid PAM passed counts, not the one the report names: {effects:?}"
    );
}

#[test]
fn only_the_authenticated_uids_session_goes_on_a_worker() {
    let records =
        |effects: &[Effect]| (effects.iter()).any(|e| matches!(e, Effect::SessionOf { .. }));
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    run.world.login_sessions = vec![logind("c9", "bert", 1001, 7, "user", "reprise-login")];
    let effects = run.on(Input::Worker(WorkerId(2), started("c9", 1000)));
    assert!(effects.contains(&Effect::Kill(WorkerId(2))), "{effects:?}");
    assert!(
        !records(&effects),
        "bert's session stays off anna's worker: {effects:?}"
    );

    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    run.world.login_sessions = vec![logind("c8", "anna", 1000, 7, "user", "reprise-login")];
    let effects = run.on(Input::Worker(WorkerId(2), started("c8", 1000)));
    let recorded = Effect::SessionOf {
        worker: WorkerId(2),
        id: "c8".into(),
        uid: 1000,
    };
    assert!(effects.contains(&recorded), "{effects:?}");

    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::CancelSession);
    run.world.login_sessions = vec![
        logind("c8", "anna", 1000, 7, "user", "reprise-login"),
        logind("c9", "bert", 1001, 7, "user", "reprise-login"),
    ];
    let effects = run.on(Input::Worker(WorkerId(2), started("c9", 1000)));
    assert!(
        !records(&effects),
        "a cancelled login takes no other uid's session: {effects:?}"
    );
    let effects = run.on(Input::Worker(WorkerId(2), started("c8", 1000)));
    assert!(
        effects.contains(&recorded),
        "a cancelled login's own session goes on its worker: {effects:?}"
    );
}

#[test]
fn a_cancelled_workers_messages_are_ignored() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.greeter(GreeterRequest::CancelSession);
    assert_eq!(run.worker(2, secret("Password:")), vec![]);
    assert_eq!(run.worker(2, authed("anna", 1000)), vec![]);
    assert_eq!(run.worker(2, started("c2", 1000)), vec![]);
    assert_eq!(run.exited(2), vec![]);
}

#[test]
fn recovery_rebuilds_the_table_and_terminates_an_orphaned_greeter() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.world.users.push(user("carl"));
    let found = vec![
        anna_on_7(),
        logind("c3", "bert", 1001, 8, "user", "reprise-login-autologin"),
        logind("c4", "carl", 1002, 2, "user", "login"),
        logind(
            "c5",
            GREETER_USER,
            960,
            1,
            "greeter",
            "reprise-login-greeter",
        ),
        logind("c6", "sddm", 961, 1, "greeter", "sddm-greeter"),
        LogindSession {
            seat: "seat1".into(),
            ..logind("c7", "carl", 1002, 9, "user", "reprise-login")
        },
    ];
    assert_eq!(
        run.recover(found),
        vec![Effect::TerminateSession("c5".into())],
        "carl's text login is not reprise-login's"
    );
    assert_eq!(
        run.start(),
        vec![],
        "the greeter waits for the old one to go"
    );
    assert_eq!(run.removed("c5", None), greeter_spawn(1));
    let notes: Vec<_> = run.greeting().users.iter().map(|u| u.note).collect();
    assert_eq!(notes, [Some(Note::LoggedOn), Some(Note::LoggedOn), None]);
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Reauth, "anna"));
    let effects = run.removed("c3", Some("c5"));
    assert_eq!(
        effects[0],
        Effect::Disallocate(8),
        "no worker of this daemon holds a recovered session's VT"
    );
    assert!(
        matches!(&effects[1..], [Effect::Reply(GreeterReply::Greeting(g))] if g.users[1].note.is_none()),
        "the login screen drops bert's note: {effects:?}"
    );

    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    let orphan = logind(
        "c5",
        GREETER_USER,
        960,
        1,
        "greeter",
        "reprise-login-greeter",
    );
    run.recover(vec![anna_on_7(), orphan]);
    assert_eq!(run.start(), vec![]);
    assert_eq!(
        run.removed("c5", Some("c1")),
        vec![],
        "anna's session holds the seat"
    );
    assert_eq!(
        run.session("c1", SessionRequest::SwitchUser),
        greeter_spawn(1)
    );
}

#[test]
fn a_session_request_from_an_unknown_session_is_ignored() {
    let mut run = Run::booted();
    assert_eq!(run.session("c9", SessionRequest::SwitchUser), vec![]);
    let hello = SessionRequest::Hello {
        interface: Interface::Blue,
    };
    assert_eq!(run.session("c9", hello), vec![]);
}

#[test]
fn a_resume_whose_session_ends_mid_conversation_kills_its_worker() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7()]);
    run.session("c1", SessionRequest::SwitchUser);
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Reauth, "anna"));
    run.worker(2, secret("Password:"));
    assert_eq!(
        regreeted(run.removed("c1", None)),
        vec![
            Effect::Kill(WorkerId(2)),
            Effect::Reply(error(ErrorKind::Failed, SESSION_ENDED)),
            Effect::Disallocate(7),
            Effect::SwitchTo(1),
        ]
    );
    assert_eq!(run.greeter(create("anna")), spawn(3, Mode::Login, "anna"));
}

#[test]
fn start_session_with_no_free_vt_fails_and_kills_the_worker() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(
        (16..=63)
            .map(|vt| {
                let (id, name) = (format!("c{vt}"), format!("u{vt}"));
                logind(
                    &id,
                    &name,
                    2000 + u32::from(vt),
                    vt,
                    "user",
                    "reprise-login",
                )
            })
            .collect(),
    );
    run.world.kernel_open = 0xff80;
    run.session("c16", SessionRequest::SwitchUser);
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    assert_eq!(
        run.greeter(GreeterRequest::StartSession),
        vec![
            Effect::Kill(WorkerId(2)),
            Effect::Reply(error(ErrorKind::Failed, NO_VT)),
        ]
    );
    assert_eq!(run.greeter(create("anna")), spawn(3, Mode::Login, "anna"));
}

#[test]
fn a_session_removed_before_its_started_is_handled_as_ended() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    assert_eq!(run.greeter(GreeterRequest::StartSession), start_on(2, 7));
    assert_eq!(run.removed("c2", None), vec![]);
    assert_eq!(
        regreeted(run.worker(2, started("c2", 1000))),
        vec![
            Effect::Reply(error(ErrorKind::Failed, SESSION_ENDED)),
            Effect::SwitchTo(1),
        ]
    );
    let notes: Vec<_> = run.greeting().users.iter().map(|u| u.note).collect();
    assert_eq!(notes, [None, None], "c2 never entered the table");
    assert_eq!(run.greeter(create("anna")), spawn(3, Mode::Login, "anna"));
    assert_eq!(run.exited(2), vec![Effect::Disallocate(7)]);

    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    run.start();
    assert_eq!(run.removed("c1", None), vec![]);
    assert_eq!(run.worker(1, started("c1", 1000)), greeter_spawn(2));
    assert_eq!(run.greeting().notice, Some(Notice::SessionEndedEarly));
}

#[test]
fn a_session_removed_after_its_worker_exited_frees_its_vt_once() {
    let mut run = Run::booted();
    run.log_in(2, "anna", 1000, "c2", 7);
    run.exited(1);
    assert_eq!(run.exited(2), vec![Effect::Disallocate(7)]);
    run.now += EARLY_END * 2;
    assert_eq!(run.removed("c2", None), greeter_spawn(3));
}

fn killed(w: WorkerId) -> Vec<Effect> {
    vec![
        Effect::Kill(w),
        Effect::Arm {
            timer: Timer::GreeterKill(w),
            after: KILL_WAIT,
        },
    ]
}

#[test]
fn a_leaving_greeter_that_lingers_is_killed_when_the_login_screen_is_wanted() {
    let mut run = Run::booted();
    run.log_in(2, "anna", 1000, "c2", 7);
    assert_eq!(
        run.session("c2", SessionRequest::SwitchUser),
        killed(GREETER)
    );
    assert_eq!(run.session("c2", SessionRequest::SwitchUser), vec![]);
    assert_eq!(run.exited(1), greeter_spawn(3));
}

#[test]
fn a_leaving_greeter_that_outlives_its_kill_has_its_session_killed() {
    let mut run = Run::booted();
    run.worker(1, started("c0", 977));
    run.log_in(2, "anna", 1000, "c2", 7);
    assert_eq!(
        run.session("c2", SessionRequest::SwitchUser),
        killed(GREETER)
    );
    let effects = run.on(Input::Timer(Timer::GreeterKill(GREETER)));
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Log(Level::Warn, _), Effect::KillSession(id)] if id == "c0"
        ),
        "{effects:?}"
    );
    assert_eq!(run.exited(1), greeter_spawn(3));
    assert_eq!(
        run.on(Input::Timer(Timer::GreeterKill(GREETER))),
        vec![],
        "a greeter that is gone needs nothing"
    );
}

#[test]
fn a_start_finishing_after_its_greeter_died_tells_the_next_greeter_nothing() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7()]);
    run.session("c1", SessionRequest::SwitchUser);
    run.greeter(create("bert"));
    run.worker(2, authed("bert", 1001));
    assert_eq!(run.greeter(GreeterRequest::StartSession), start_on(2, 8));
    assert_eq!(run.greeter_gone(), vec![Effect::Kill(GREETER)]);
    assert_eq!(
        run.exited(1),
        vec![],
        "no new greeter while bert's session starts"
    );
    assert_eq!(
        run.session("c1", SessionRequest::SwitchUser),
        greeter_spawn(3)
    );
    assert_eq!(
        run.worker(2, started("c2", 1001)),
        vec![Effect::Remember(Remembered {
            last_user: Some("bert".into()),
            last_interface: None,
            last_outputs: Vec::new(),
            high_contrast: None,
        })],
        "greeter 3 asked for no session"
    );
    assert_eq!(run.exited(3), greeter_spawn(4), "greeter 3 was not leaving");
}

#[test]
fn a_started_before_start_ends_that_session() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    let effects = run.worker(2, started("c2", 1000));
    assert!(
        matches!(
            effects.as_slice(),
            [
                Effect::Log(..),
                Effect::TerminateSession(id),
                Effect::Kill(WorkerId(2)),
                Effect::Reply(GreeterReply::Error {
                    kind: ErrorKind::Failed,
                    ..
                }),
            ] if id == "c2"
        ),
        "{effects:?}"
    );
    assert_eq!(run.exited(2), vec![]);
    assert_eq!(run.greeter(create("anna")), spawn(3, Mode::Login, "anna"));
}

#[test]
fn cancel_is_refused_once_the_session_starts_or_unlocks() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    let effects = run.greeter(GreeterRequest::CancelSession);
    assert!(is_refused(&effects), "{effects:?}");

    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7()]);
    run.session("c1", SessionRequest::SwitchUser);
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    let effects = run.greeter(GreeterRequest::CancelSession);
    assert!(is_refused(&effects), "{effects:?}");
}

#[test]
fn a_start_that_never_reports_started_times_out() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    let effects = regreeted(run.on(Input::Timer(Timer::Start(WorkerId(2)))));
    assert!(
        matches!(
            effects.as_slice(),
            [
                Effect::Kill(WorkerId(2)),
                Effect::Reply(GreeterReply::Error {
                    kind: ErrorKind::Failed,
                    ..
                }),
                Effect::SwitchTo(1),
            ]
        ),
        "{effects:?}"
    );
    assert_eq!(run.greeter(create("bert")), spawn(3, Mode::Login, "bert"));
    assert_eq!(run.on(Input::Timer(Timer::Start(WorkerId(2)))), vec![]);
    assert_eq!(run.exited(2), vec![Effect::Disallocate(7)]);

    let mut run = Run::booted();
    run.log_in(2, "anna", 1000, "c2", 7);
    assert_eq!(
        run.on(Input::Timer(Timer::Start(WorkerId(2)))),
        vec![],
        "c2 started in time"
    );
}

#[test]
fn an_autologin_that_never_starts_times_out_to_the_login_screen() {
    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    run.start();
    let effects = run.on(Input::Timer(Timer::Start(WorkerId(1))));
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Kill(WorkerId(1)), Effect::Log(..), ..]
        ),
        "{effects:?}"
    );
    assert_eq!(
        effects[2..],
        greeter_spawn(2)[..],
        "the login screen comes up without waiting for the worker"
    );
    assert_eq!(run.exited(1), vec![Effect::Disallocate(7)]);
    assert_eq!(run.exited(2), greeter_spawn(3));
}

#[test]
fn an_orphan_removed_while_an_unknown_session_holds_the_seat_still_brings_the_greeter() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    let orphan = logind(
        "c5",
        GREETER_USER,
        960,
        1,
        "greeter",
        "reprise-login-greeter",
    );
    run.recover(vec![orphan]);
    assert_eq!(run.start(), vec![]);
    assert_eq!(
        run.removed("c5", Some("tty2-session")),
        greeter_spawn(1),
        "a text login is not a session of this daemon"
    );
}

#[test]
fn a_restart_over_the_login_screen_still_logs_the_autologin_user_in() {
    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    let orphan = logind(
        "c5",
        GREETER_USER,
        960,
        1,
        "greeter",
        "reprise-login-greeter",
    );
    run.recover(vec![orphan]);
    assert_eq!(run.start(), vec![], "the old login screen goes first");
    let effects = run.removed("c5", None);
    assert!(
        matches!(
            effects.first(),
            Some(Effect::Spawn {
                job: Job {
                    mode: Mode::Autologin,
                    ..
                },
                ..
            })
        ),
        "{effects:?}"
    );
}

#[test]
fn a_restart_with_sessions_and_no_session_on_screen_brings_the_login_screen() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    assert_eq!(run.d.recover(vec![anna_on_7()], None), vec![]);
    assert_eq!(run.start(), greeter_spawn(1));
}

#[test]
fn the_greeter_waits_for_an_orphan_whatever_asks_for_it() {
    let orphan = || {
        logind(
            "c5",
            GREETER_USER,
            960,
            1,
            "greeter",
            "reprise-login-greeter",
        )
    };
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7(), orphan()]);
    assert_eq!(run.start(), vec![]);
    assert_eq!(run.session("c1", SessionRequest::SwitchUser), vec![]);
    assert_eq!(
        run.removed("c5", Some("c1")),
        greeter_spawn(1),
        "c1 asked for the login screen"
    );

    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    run.recover(vec![anna_on_7(), orphan()]);
    run.start();
    assert_eq!(run.removed("c1", None), vec![Effect::Disallocate(7)]);
    assert_eq!(run.removed("c5", None), greeter_spawn(1));
}

#[test]
fn a_late_session_of_a_timed_out_start_leaves_the_next_starting_login_on_its_vt() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    run.on(Input::Timer(Timer::Start(WorkerId(2))));
    run.greeter(create("bob"));
    run.worker(3, authed("bob", 1001));
    run.greeter(GreeterRequest::StartSession);
    let effects = run.worker(2, started("c2", 1000));
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Log(..), Effect::TerminateSession(id)] if id == "c2"
        ),
        "bob's start keeps the console: {effects:?}"
    );
}

#[test]
fn a_start_never_takes_the_vt_of_a_timed_out_start_still_running() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    assert_eq!(run.greeter(GreeterRequest::StartSession), start_on(2, 7));
    run.on(Input::Timer(Timer::Start(WorkerId(2))));
    run.greeter(create("bob"));
    run.worker(3, authed("bob", 1001));
    assert_eq!(
        run.greeter(GreeterRequest::StartSession),
        start_in(3, 8, Some(Interface::Classic)),
        "VT 7 is the stalled worker's until it exits"
    );
}

#[test]
fn a_timed_out_start_whose_session_comes_up_late_returns_to_the_login_screen() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    run.on(Input::Timer(Timer::Start(WorkerId(2))));
    let effects = regreeted(run.worker(2, started("c2", 1000)));
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Log(..), Effect::TerminateSession(id), Effect::SwitchTo(1)] if id == "c2"
        ),
        "{effects:?}"
    );
    let notes: Vec<_> = run.greeting().users.iter().map(|u| u.note).collect();
    assert_eq!(notes, [None, None], "c2 never entered the table");
    assert_eq!(run.exited(2), vec![Effect::Disallocate(7)]);

    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.greeter(GreeterRequest::StartSession);
    run.on(Input::Timer(Timer::Start(WorkerId(2))));
    assert_eq!(run.removed("c9", Some("c8")), vec![]);
    assert_eq!(
        regreeted(run.removed("c2", None)),
        vec![Effect::SwitchTo(1)],
        "the timed-out worker's session left the seat empty"
    );
    run.exited(2);
    assert_eq!(
        run.removed("c3", None),
        vec![],
        "no worker timed out any more"
    );
}

#[test]
fn a_greeter_that_never_starts_times_out_and_counts_as_failed() {
    let mut run = Run::booted();
    let effects = run.on(Input::Timer(Timer::Start(GREETER)));
    assert!(
        matches!(
            effects.as_slice(),
            [Effect::Kill(GREETER), Effect::Log(..), ..]
        ),
        "{effects:?}"
    );
    assert_eq!(effects[2..], greeter_spawn(2)[..]);
    assert_eq!(
        run.worker(1, started("c1", 960)),
        vec![
            Effect::Log(
                log::Level::Warn,
                "session c1 opened after its start timed out; ending it".into()
            ),
            Effect::TerminateSession("c1".into()),
        ]
    );
    assert_eq!(run.exited(1), vec![]);
    run.on(Input::Timer(Timer::Start(WorkerId(2))));
    let effects = run.on(Input::Timer(Timer::Start(WorkerId(3))));
    assert!(
        matches!(
            effects.as_slice(),
            [
                Effect::Kill(WorkerId(3)),
                Effect::Log(..),
                Effect::SwitchTo(2),
                Effect::Log(..)
            ]
        ),
        "{effects:?}"
    );
    assert_eq!(
        run.removed("c9", None),
        vec![],
        "the text login stays: a stalled greeter holds no VT but 1"
    );

    let mut run = Run::booted();
    assert_eq!(run.worker(1, started("c1", 960)), vec![]);
    assert_eq!(run.on(Input::Timer(Timer::Start(GREETER))), vec![]);
}

#[test]
fn start_session_without_a_worker_says_the_login_ended() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.d.conversation.as_mut().expect("conversation").worker = None;
    assert_eq!(
        run.greeter(GreeterRequest::StartSession),
        reply(error(ErrorKind::Failed, WORKER_ENDED))
    );
}

#[test]
fn greeter_requests_while_no_greeter_runs_are_ignored() {
    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    run.recover(vec![]);
    run.start();
    assert_eq!(run.greeter(create("bert")), vec![]);
    assert_eq!(run.greeter(GreeterRequest::Hello), vec![]);
}

#[test]
fn a_greeters_gone_arriving_after_its_exit_spares_the_next_greeter() {
    let mut run = Run::booted();
    assert_eq!(run.exited(1), greeter_spawn(2));
    assert_eq!(run.on(Input::GreeterGone(GREETER)), vec![]);
    assert_eq!(
        run.on(Input::GreeterRequest(GREETER, create("anna"))),
        vec![]
    );
    assert_eq!(run.greeter(create("anna")), spawn(3, Mode::Login, "anna"));
}

#[test]
fn an_account_resolving_to_uid_0_fails_like_a_wrong_password() {
    let mut run = Run::booted();
    assert_eq!(run.greeter(create("toor")), spawn(2, Mode::Login, "toor"));
    assert_eq!(
        run.worker(2, authed("root", 0)),
        vec![
            Effect::Log(log::Level::Warn, "a login as root was refused".into()),
            Effect::Kill(WorkerId(2)),
            Effect::Reply(error(ErrorKind::Auth, AUTH_FAILED)),
        ]
    );
    assert_eq!(
        run.greeter(GreeterRequest::StartSession),
        reply(error(ErrorKind::Refused, NOT_AUTHENTICATED))
    );
}

#[test]
fn autologin_never_unlocks_a_session_its_user_already_has() {
    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    run.recover(vec![]);
    run.start();
    run.d.sessions.insert(SessionEntry {
        id: "c1".into(),
        user: "anna".into(),
        uid: 1000,
        vt: 8,
        started: None,
        background: false,
        interface: None,
        outputs: Vec::new(),
    });
    let effects = run.worker(1, started("c2", 1000));
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::UnlockSession(_))),
        "{effects:?}"
    );
    assert_eq!(effects[0], Effect::TerminateSession("c2".into()));
    assert_eq!(effects[2..], greeter_spawn(2)[..], "{effects:?}");
    assert!(run.d.conversation.is_none());
}

#[test]
fn a_login_the_greeter_leaves_unanswered_for_auth_wait_is_cancelled() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, secret("Password:"));
    run.now += AUTH_WAIT / 2;
    run.greeter(answer("hunter2"));
    run.now += AUTH_WAIT / 2;
    assert_eq!(
        run.on(Input::Timer(Timer::Auth(WorkerId(2)))),
        vec![Effect::Arm {
            timer: Timer::Auth(WorkerId(2)),
            after: AUTH_WAIT / 2,
        }],
        "an answer restarts the wait"
    );
    run.now += AUTH_WAIT / 2;
    assert_eq!(
        run.on(Input::Timer(Timer::Auth(WorkerId(2)))),
        vec![
            Effect::Kill(WorkerId(2)),
            Effect::Reply(error(ErrorKind::Failed, AUTH_TIMED_OUT)),
        ]
    );
    assert_eq!(run.greeter(create("bert")), spawn(3, Mode::Login, "bert"));
}

#[test]
fn the_auth_wait_ends_with_authentication() {
    let mut run = Run::booted();
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    run.now += AUTH_WAIT * 2;
    assert_eq!(run.on(Input::Timer(Timer::Auth(WorkerId(2)))), vec![]);
}

#[test]
fn an_orphan_that_does_not_end_is_retried_then_given_up_on() {
    let mut run = Run::new(LoginConfig::default(), Remembered::default());
    let orphan = logind(
        "c5",
        GREETER_USER,
        960,
        1,
        "greeter",
        "reprise-login-greeter",
    );
    assert_eq!(
        run.recover(vec![orphan]),
        vec![Effect::TerminateSession("c5".into())]
    );
    assert_eq!(run.start(), vec![]);
    let failed = || Input::TerminateFailed {
        id: "c5".into(),
        seat_active: None,
    };
    for n in 0..TERMINATE_TRIES - 1 {
        assert_eq!(
            run.on(failed()),
            vec![Effect::Arm {
                timer: Timer::Terminate("c5".into()),
                after: TERMINATE_RETRY * 2u32.pow(n),
            }]
        );
        assert_eq!(
            run.on(Input::Timer(Timer::Terminate("c5".into()))),
            vec![Effect::TerminateSession("c5".into())]
        );
    }
    let effects = run.on(failed());
    assert!(
        matches!(&effects[0], Effect::Log(log::Level::Warn, text) if text.contains("c5")),
        "{effects:?}"
    );
    assert_eq!(effects[1..], greeter_spawn(1)[..]);
    assert_eq!(run.removed("c5", None), vec![], "its late removal");
    assert_eq!(run.on(Input::Timer(Timer::Terminate("c5".into()))), vec![]);
}

#[test]
fn a_resume_whose_switch_fails_locks_the_session_again_and_keeps_the_login_screen() {
    let mut run = Run::anna_switched(Remembered::default());
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Reauth, "anna"));
    run.worker(2, authed("anna", 1000));
    assert_eq!(run.greeter(GreeterRequest::StartSession), unlock("c1", 1));
    assert_eq!(
        run.on(Input::Unlocked { id: "c1".into() }),
        resumed(7, "anna")
    );
    assert_eq!(
        run.on(Input::SwitchFailed { vt: 7 }),
        std::iter::once(Effect::LockSession("c1".into()))
            .chain(killed(WorkerId(1)))
            .collect::<Vec<_>>(),
        "the leaving greeter is replaced"
    );
    assert_eq!(run.exited(1), greeter_spawn(3));
    assert_eq!(
        run.on(Input::SwitchFailed { vt: 9 }),
        vec![],
        "no session on VT 9"
    );
}

#[test]
fn the_console_moving_to_vt_1_with_no_login_screen_brings_one() {
    let mut run = Run::booted();
    run.log_in(2, "anna", 1000, "c1", 7);
    assert_eq!(
        run.on(Input::ConsoleOnGreeterVt),
        killed(WorkerId(1)),
        "the leaving greeter is replaced"
    );
    assert_eq!(run.exited(1), greeter_spawn(3));
    assert_eq!(run.on(Input::ConsoleOnGreeterVt), vec![], "one runs");

    let mut run = Run::booted();
    run.log_in(2, "anna", 1000, "c1", 7);
    assert_eq!(run.exited(1), vec![], "the greeter left");
    assert_eq!(run.on(Input::ConsoleOnGreeterVt), greeter_spawn(3));
}

#[test]
fn the_console_on_vt_1_while_autologin_starts_brings_no_login_screen() {
    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    run.recover(vec![]);
    run.start();
    assert_eq!(run.on(Input::ConsoleOnGreeterVt), vec![]);
}

#[test]
fn a_login_first_ends_its_users_closing_sessions_the_table_does_not_hold() {
    let ends = || {
        vec![
            Effect::Log(
                Level::Info,
                "ending anna's leftover session c9 before a new one".into(),
            ),
            Effect::StopSession("c9".into()),
        ]
    };
    let mut run = Run::booted();
    run.world.login_sessions = vec![
        closing(logind("c9", "anna", 1000, 8, "user", "reprise-login")),
        closing(logind("c8", "bert", 1001, 9, "user", "reprise-login")),
        closing(logind("c7", "anna", 1000, 0, "user", "sshd")),
    ];
    assert_eq!(run.greeter(create("anna")), spawn(2, Mode::Login, "anna"));
    run.worker(2, authed("anna", 1000));
    let mut expected = ends();
    expected.extend(start_on(2, 7));
    assert_eq!(run.greeter(GreeterRequest::StartSession), expected);

    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    run.world.login_sessions = vec![closing(logind(
        "c9",
        "anna",
        1000,
        8,
        "user",
        "reprise-login-autologin",
    ))];
    let started = run.start();
    assert_eq!(started[1..3], ends()[..], "{started:?}");
    assert!(matches!(started[3], Effect::ToWorker { .. }), "{started:?}");
}

#[test]
fn a_live_session_the_table_missed_is_adopted_and_never_stopped() {
    let stops = |e: &[Effect]| e.iter().any(|e| matches!(e, Effect::StopSession(_)));
    let mut run = Run::booted();
    run.world.login_sessions = vec![logind("c9", "anna", 1000, 8, "user", "reprise-login")];
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    let effects = run.greeter(GreeterRequest::StartSession);
    assert!(!stops(&effects), "{effects:?}");
    assert!(effects.contains(&Effect::Kill(WorkerId(2))), "{effects:?}");
    assert!(
        effects.contains(&Effect::UnlockSession("c9".into())),
        "anna's login resumes c9: {effects:?}"
    );
    assert_eq!(run.greeting().users[0].note, Some(Note::LoggedOn));

    let config = LoginConfig {
        autologin_user: Some("anna".into()),
        ..LoginConfig::default()
    };
    let mut run = Run::new(config, Remembered::default());
    run.world.login_sessions = vec![logind(
        "c9",
        "anna",
        1000,
        8,
        "user",
        "reprise-login-autologin",
    )];
    let started = run.start();
    assert!(!stops(&started), "{started:?}");
    assert!(
        started.ends_with(&greeter_spawn(1)),
        "no autologin beside c9: {started:?}"
    );
}

#[test]
fn a_session_of_another_uid_with_the_same_name_is_neither_adopted_nor_stopped() {
    let mut run = Run::booted();
    run.world.login_sessions = vec![
        logind("c9", "anna", 2000, 8, "user", "reprise-login"),
        closing(logind("c8", "anna", 2000, 9, "user", "reprise-login")),
    ];
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    assert_eq!(
        run.greeter(GreeterRequest::StartSession),
        start_on(2, 7),
        "uid 1000 starts its own session"
    );
    assert_eq!(run.greeting().users[0].note, None);
}

#[test]
fn a_login_session_without_a_vt_is_not_adopted() {
    let mut run = Run::booted();
    run.world.login_sessions = vec![logind("c9", "anna", 1000, 0, "user", "reprise-login")];
    run.greeter(create("anna"));
    run.worker(2, authed("anna", 1000));
    assert_eq!(run.greeter(GreeterRequest::StartSession), start_on(2, 7));
}
