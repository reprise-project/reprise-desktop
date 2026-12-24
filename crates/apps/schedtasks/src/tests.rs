use super::*;
use repriseapp::BTN_LEFT;
use reprisekit::pointer::Interaction;
use std::sync::mpsc::{Receiver, Sender, channel};

fn test_ctx(theme: reprisekit::theme::Theme, size: (i32, i32)) -> Ctx {
    Ctx::new(
        theme,
        reprisekit::text::TextRenderer::load(&reprisekit::theme::FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::Waker::noop(),
    )
    .with_size(size)
}

fn ctx() -> Ctx {
    test_ctx(reprisekit::theme::Theme::default(), CLIENT)
}

struct Window {
    app: SchedTasks,
    cmds: Receiver<Cmd>,
    updates: Sender<Update>,
}

fn window() -> Window {
    let (cmds_tx, cmds) = channel();
    let (updates, updates_rx) = channel();
    let mut app = SchedTasks::new();
    app.is_12h = false;
    app.bus = Some(Bus {
        cmds: cmds_tx,
        updates: updates_rx,
        worker: None,
    });
    app.sync();
    Window { app, cmds, updates }
}

impl Window {
    fn tell(&mut self, u: Update) {
        self.updates.send(u).unwrap();
        self.app.wake();
    }

    fn list(&mut self, tasks: Vec<Task>) {
        let timers: Vec<String> = tasks.iter().map(|t| t.timer.clone()).collect();
        self.tell(Update::Tasks(Ok(tasks)));
        for timer in timers {
            self.tell(Update::LastRun(timer, None));
        }
    }

    fn pick(&mut self, timer: &str) {
        let i = self.app.tasks.iter().position(|t| t.timer == timer);
        self.app.list.view.selection.set_only(i);
        self.app.sync();
    }

    fn sent(&self) -> Vec<Cmd> {
        self.cmds.try_iter().collect()
    }

    fn press(&mut self, id: &'static str) -> Reply {
        let mut ctx = ctx();
        let (x, y) = {
            let r = self.app.form.item(id).unwrap().rect;
            (r.x + 4, r.y + 4)
        };
        let press = PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: Default::default(),
        };
        self.app.event(MAIN, Event::Pointer(press), &mut ctx);
        let release = PointerInput::Release {
            x,
            y,
            button: BTN_LEFT,
            mods: Default::default(),
        };
        self.app.event(MAIN, Event::Pointer(release), &mut ctx)
    }
}

fn backup() -> Task {
    Task {
        timer: "backup.timer".into(),
        service: "backup.service".into(),
        description: "Copy the photos".into(),
        timer_state: "active".into(),
        file_state: "enabled".into(),
        service_state: "inactive".into(),
        calendar: vec![("OnCalendar".into(), "*-*-* 03:00:00".into())],
        result: "success".into(),
        command: "/usr/bin/rsync -a /home/u/Photos /mnt".into(),
        file: "/home/u/.config/systemd/user/backup.timer".into(),
        ..Task::default()
    }
}

fn cleanup() -> Task {
    Task {
        timer: "cleanup.timer".into(),
        service: "cleanup.service".into(),
        description: "cleanup.service".into(),
        timer_state: "inactive".into(),
        file_state: "disabled".into(),
        service_state: "inactive".into(),
        monotonic: vec![("OnUnitActiveUSec".into(), 3_600_000_000)],
        file: "/home/u/.config/systemd/user/cleanup.timer".into(),
        ..Task::default()
    }
}

fn made() -> Task {
    Task {
        timer: "reprise-task-back-up.timer".into(),
        service: "reprise-task-back-up.service".into(),
        description: "Back up".into(),
        file: "/home/u/.config/systemd/user/reprise-task-back-up.timer".into(),
        ours: true,
        ..backup()
    }
}

fn key(sym: u32, text: Option<&str>) -> Event {
    Event::Key(KeyInput {
        sym,
        utf8: text.map(String::from),
        mods: Default::default(),
        edit: text.map(|t| reprisekit::textedit::EditKey::Insert(t.into())),
    })
}

fn latest(service: &str) -> output::Source {
    output::Source::new(service, "")
}

fn enabled(app: &SchedTasks, id: &str) -> bool {
    match app.form.item(id).map(|i| &i.control) {
        Some(Control::Button { enabled, .. }) => *enabled,
        _ => panic!("no {id}"),
    }
}

fn label(app: &SchedTasks, id: &str) -> String {
    match app.form.item(id).map(|i| &i.control) {
        Some(Control::Button { label, .. }) => label.clone(),
        Some(Control::Label { text, .. }) => text.clone(),
        _ => panic!("no {id}"),
    }
}

#[test]
fn the_tasks_fill_the_rows_and_the_status_line() {
    let mut w = window();
    assert_eq!(label(&w.app, STATUS), "", "not listed yet");
    w.list(vec![]);
    assert_eq!(label(&w.app, STATUS), "No scheduled tasks.");
    w.list(vec![backup(), cleanup()]);
    assert_eq!(
        w.app.list.view.rows.cells,
        [
            [
                "Copy the photos",
                "Every day at 03:00",
                "",
                "Never",
                "Ready"
            ]
            .map(String::from),
            ["cleanup", "Every 1 h", "", "Never", "Disabled"].map(String::from),
        ]
    );
    assert_eq!(label(&w.app, STATUS), "2 tasks");
    w.tell(Update::Tasks(Err("Connection refused".into())));
    assert_eq!(
        label(&w.app, STATUS),
        "The service manager did not list the tasks: Connection refused"
    );
}

#[test]
fn the_buttons_follow_the_task_picked() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup(), cleanup()])));
    for id in [RUN, TOGGLE, PROPERTIES] {
        assert!(!enabled(&w.app, id), "{id} greys with nothing picked");
    }
    w.pick("backup.timer");
    assert!(enabled(&w.app, RUN) && enabled(&w.app, TOGGLE) && enabled(&w.app, PROPERTIES));
    assert_eq!(label(&w.app, TOGGLE), "&Disable");
    w.pick("cleanup.timer");
    assert_eq!(label(&w.app, TOGGLE), "&Enable");
    let running = Task {
        service_state: "active".into(),
        ..cleanup()
    };
    w.tell(Update::Tasks(Ok(vec![backup(), running])));
    assert!(!enabled(&w.app, RUN), "a running task does not start twice");
    assert_eq!(
        w.app.picked().map(|t| t.timer.as_str()),
        Some("cleanup.timer"),
        "the pick stays on its timer"
    );
}

#[test]
fn run_now_enable_and_disable_ask_the_service_manager() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup(), cleanup()])));
    w.pick("backup.timer");
    w.press(RUN);
    w.press(TOGGLE);
    w.pick("cleanup.timer");
    w.press(TOGGLE);
    assert_eq!(
        w.sent(),
        [
            Cmd::Run("backup.service".into()),
            Cmd::Turn {
                timer: "backup.timer".into(),
                file_state: "enabled".into(),
                on: false
            },
            Cmd::Turn {
                timer: "cleanup.timer".into(),
                file_state: "disabled".into(),
                on: true
            },
        ]
    );
    w.tell(Update::Returns("backup.timer".into()));
    let said = w.app.note.shown().map(|b| b.fields.text.as_str());
    assert_eq!(
        said,
        Some(
            "Copy the photos is stopped until you log on again. A setting outside Scheduled Tasks turns it on at every log on."
        )
    );
}

fn centre(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

#[test]
fn a_button_let_go_off_it_does_nothing() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup()])));
    w.pick("backup.timer");
    let mut ctx = ctx();
    let (x, y) = centre(w.app.form.item(RUN).unwrap().rect);
    let (lx, ly) = centre(w.app.list_rect(&ctx));
    let events = [
        PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: Default::default(),
        },
        PointerInput::Motion { x: lx, y: ly },
        PointerInput::Release {
            x: lx,
            y: ly,
            button: BTN_LEFT,
            mods: Default::default(),
        },
    ];
    for ev in events {
        w.app.event(MAIN, Event::Pointer(ev), &mut ctx);
    }
    assert_eq!(w.sent(), [], "Run Now let go over the list runs nothing");
    w.press(RUN);
    assert_eq!(w.sent(), [Cmd::Run("backup.service".into())]);
}

#[test]
fn a_button_lights_under_the_pointer_in_blue() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup()])));
    w.pick("backup.timer");
    let blue = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Blue);
    let mut ctx = test_ctx(blue, CLIENT);
    w.app
        .draw_main(&mut Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32), &ctx);
    let (x, y) = centre(w.app.form.item(TOGGLE).unwrap().rect);
    let toggle = w.app.form.index_of(TOGGLE).unwrap();
    let lit = |w: &Window| w.app.form.lit(toggle, form::Light::Body);
    let over = w.app.event(
        MAIN,
        Event::Pointer(PointerInput::Motion { x, y }),
        &mut ctx,
    );
    assert!(over.redraw);
    assert_eq!(lit(&w), Interaction::Hot);
    let gone = w
        .app
        .event(MAIN, Event::Pointer(PointerInput::Leave), &mut ctx);
    assert!(gone.redraw);
    assert_eq!(lit(&w), Interaction::Idle, "nothing stays lit");
}

fn glass(mode: reprisekit::glass::Mode) -> reprisekit::theme::Theme {
    let g = reprisekit::glass::Settings {
        mode,
        ..Default::default()
    };
    let i = reprisekit::interface::Interface::Glass;
    reprisekit::interfaces::theme_with(i, reprisekit::blue::Variant::Blue, false, &g)
}

fn in_glass(tasks: Vec<Task>) -> (Window, Ctx) {
    let mut w = window();
    w.list(tasks);
    let mut ctx = test_ctx(glass(reprisekit::glass::Mode::Light), CLIENT);
    w.app.event(MAIN, Event::Resized, &mut ctx);
    (w, ctx)
}

fn bar_labels(app: &SchedTasks) -> Vec<&str> {
    (app.cmdbar.bar.left.iter())
        .map(|i| i.label.as_str())
        .collect()
}

fn bar_live(app: &SchedTasks) -> Vec<&str> {
    (app.cmdbar.bar.left.iter())
        .filter(|i| i.enabled)
        .map(|i| i.label.as_str())
        .collect()
}

#[test]
fn the_command_bar_keeps_every_command_in_place_and_greys_those_the_pick_has_no_use_for() {
    let (mut w, _ctx) = in_glass(vec![backup(), made()]);
    assert!(w.app.form.item(RUN).is_none(), "no push buttons");
    let all = [
        "New Task...",
        "Run Now",
        "Stop",
        "Disable",
        "Properties",
        "View Output",
        "Edit...",
        "Delete",
    ];
    assert_eq!(bar_labels(&w.app), all);
    assert_eq!(bar_live(&w.app), ["New Task..."], "nothing picked");
    w.pick("backup.timer");
    assert_eq!(bar_labels(&w.app), all);
    let theirs = [
        "New Task...",
        "Run Now",
        "Disable",
        "Properties",
        "View Output",
    ];
    assert_eq!(bar_live(&w.app), theirs);
    w.pick("reprise-task-back-up.timer");
    let ours = [
        "New Task...",
        "Run Now",
        "Disable",
        "Properties",
        "View Output",
        "Edit...",
        "Delete",
    ];
    assert_eq!(bar_live(&w.app), ours, "a task New Task made");
}

#[test]
fn a_double_click_on_run_now_does_not_stop_the_task_it_started() {
    let (mut w, mut ctx) = in_glass(vec![made()]);
    w.pick("reprise-task-back-up.timer");
    let (x, y) = centre(w.app.bar_layout(&ctx).items[1].main);
    let mut click = |w: &mut Window| {
        let press = PointerInput::Press {
            x,
            y,
            button: BTN_LEFT,
            time: 0,
            mods: Default::default(),
        };
        let release = PointerInput::Release {
            x,
            y,
            button: BTN_LEFT,
            mods: Default::default(),
        };
        w.app.event(MAIN, Event::Pointer(press), &mut ctx);
        w.app.event(MAIN, Event::Pointer(release), &mut ctx);
    };
    click(&mut w);
    let running = Task {
        service_state: "activating".into(),
        ..made()
    };
    w.tell(Update::Tasks(Ok(vec![running])));
    click(&mut w);
    assert_eq!(w.sent(), [Cmd::Run("reprise-task-back-up.service".into())]);
    assert!(bar_live(&w.app).contains(&"Stop"));
}

#[test]
fn a_bar_command_runs_on_its_release_over_it() {
    let (mut w, mut ctx) = in_glass(vec![backup()]);
    w.pick("backup.timer");
    let l = w.app.bar_layout(&ctx);
    let (x, y) = centre(l.items[1].main);
    let ev = |press: bool| {
        Event::Pointer(match press {
            true => PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                time: 0,
                mods: Default::default(),
            },
            false => PointerInput::Release {
                x,
                y,
                button: BTN_LEFT,
                mods: Default::default(),
            },
        })
    };
    w.app.event(MAIN, ev(true), &mut ctx);
    assert_eq!(w.sent(), [], "a press holds it");
    w.app.event(MAIN, ev(false), &mut ctx);
    assert_eq!(w.sent(), [Cmd::Run("backup.service".into())]);
}

#[test]
fn tab_reaches_the_command_bar_and_alt_letters_still_work() {
    use reprisekit::controls::commandbar::Hit;
    let (mut w, mut ctx) = in_glass(vec![backup()]);
    w.pick("backup.timer");
    w.app.event(MAIN, key(keysym::TAB, None), &mut ctx);
    assert_eq!(
        w.app.cmdbar.bar.focus,
        Some(Hit::Item(0)),
        "Tab lands on New Task..."
    );
    w.app.event(MAIN, key(keysym::RIGHT, None), &mut ctx);
    w.app.event(MAIN, key(keysym::RETURN, None), &mut ctx);
    assert_eq!(
        w.sent(),
        [Cmd::Run("backup.service".into())],
        "Enter on Run Now"
    );
    w.app.event(MAIN, key(keysym::TAB, None), &mut ctx);
    assert!(!w.app.cmdbar.focused(), "Tab again goes back to the list");
    let alt_d = Event::Key(KeyInput {
        sym: 'd' as u32,
        utf8: Some("d".into()),
        mods: repriseapp::Mods {
            alt: true,
            ..Default::default()
        },
        edit: Some(reprisekit::textedit::EditKey::Insert("d".into())),
    });
    w.app.event(MAIN, alt_d, &mut ctx);
    let off = Cmd::Turn {
        timer: "backup.timer".into(),
        file_state: "enabled".into(),
        on: false,
    };
    assert_eq!(w.sent(), [off], "Alt+D disables");
}

/// A state's name, the window's width and what sets the bar in it.
type State = (&'static str, i32, fn(&mut SchedTasks));

fn glass_states() -> Vec<(String, Canvas)> {
    use reprisekit::controls::commandbar::Hit;
    use reprisekit::glass::Mode;
    let mut w = window();
    w.list(vec![backup(), cleanup()]);
    w.pick("backup.timer");
    let mut out = Vec::new();
    for mode in [Mode::Light, Mode::Dark] {
        for s in [1, 2] {
            let states: [State; 4] = [
                ("rest", CLIENT.0, |_| {}),
                ("run hot", CLIENT.0, |a| {
                    a.cmdbar.bar.hot = Some(Hit::Item(1))
                }),
                ("new focused", CLIENT.0, |a| {
                    a.cmdbar.bar.focus = Some(Hit::Item(0))
                }),
                ("folded", 330, |a| a.cmdbar.bar.pressed = Some(Hit::More)),
            ];
            for (name, width, set) in states {
                let ctx = test_ctx(glass(mode), (width, CLIENT.1));
                w.app.adopt(&ctx.forms());
                let bar = &mut w.app.cmdbar.bar;
                (bar.hot, bar.focus, bar.pressed) = (None, None, None);
                set(&mut w.app);
                w.app.flow(&ctx);
                let mut c = Canvas::with_scale(width as u32, CLIENT.1 as u32, s);
                w.app.draw_main(&mut c, &ctx);
                out.push((format!("{name} {mode:?} {s}"), c));
            }
        }
    }
    out
}

#[test]
fn the_glass_command_bar_sits_on_its_pixels_per_state() {
    reprisekit::pins::fonts();
    let got: Vec<(String, u64)> = (glass_states().iter())
        .map(|(k, c)| (k.clone(), fnv(c)))
        .collect();
    let file = reprisekit::crate_dir!().join("tests/pins/commandbar.txt");
    reprisekit::pins::check_file(&file, &got);
}

#[test]
fn f5_reads_the_tasks_again() {
    let mut w = window();
    let f5 = KeyInput {
        sym: keysym::F5,
        utf8: None,
        mods: Default::default(),
        edit: None,
    };
    w.app.event(MAIN, Event::Key(f5), &mut ctx());
    assert_eq!(w.sent(), [Cmd::Refresh]);
}

#[test]
fn properties_opens_a_sheet_that_closes_with_its_timer() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup(), cleanup()])));
    w.pick("backup.timer");
    w.press(PROPERTIES);
    let titles: Vec<String> = w.app.children().into_iter().map(|c| c.title).collect();
    assert_eq!(titles, ["Copy the photos Properties"]);
    w.tell(Update::Tasks(Ok(vec![cleanup()])));
    assert!(w.app.props.is_none(), "the timer is gone");
}

#[test]
fn properties_has_a_task_new_task_made_make_up_missed_runs() {
    let tmp = tempfile::tempdir().unwrap();
    let folders = units::Folders {
        own: tmp.path().into(),
        search: vec![],
        runs: None,
    };
    let was = units::NewTask {
        name: "Back up".into(),
        program: "/bin/sh".into(),
        args: vec![],
        schedule: units::Schedule::Daily { at: (3, 0) },
        run_missed: false,
    };
    let timer = units::write(&folders, &was, &[], None).unwrap();
    let ours = Task {
        file: tmp.path().join(&timer).to_string_lossy().into_owned(),
        ..made()
    };
    let at_log_on = Task {
        timer: "reprise-task-log-on.timer".into(),
        calendar: vec![],
        monotonic: vec![("OnStartupUSec".into(), 30_000_000)],
        ..made()
    };
    let theirs = Task {
        run_missed: true,
        ..backup()
    };
    let listed = || Update::Tasks(Ok(vec![at_log_on.clone(), theirs.clone(), ours.clone()]));
    let mut w = window();
    w.tell(listed());
    let missed = |w: &Window| {
        let page = &w.app.props.as_ref().unwrap().sheet.pages[0];
        match page.item(props::MISSED).map(|i| &i.control) {
            Some(Control::Check {
                checked, enabled, ..
            }) => (*checked, *enabled),
            _ => panic!("no check box"),
        }
    };
    for (timer, state) in [
        (at_log_on.timer.as_str(), (false, false)),
        (theirs.timer.as_str(), (true, false)),
        (timer.as_str(), (false, true)),
    ] {
        w.pick(timer);
        w.app.act(Act::Properties);
        assert_eq!(missed(&w), state, "{timer}");
    }
    let lit = |w: &Window| w.app.props.as_ref().unwrap().sheet.apply_lit();
    let alt = |c: &str| {
        let Event::Key(mut k) = key(c.as_bytes()[0].into(), Some(c)) else {
            unreachable!()
        };
        k.mods.alt = true;
        Event::Key(k)
    };
    w.app.event(PROPS, alt("m"), &mut ctx());
    assert_eq!((missed(&w), lit(&w)), ((true, true), true));
    w.tell(listed());
    assert!(missed(&w).0, "a read leaves a tick not applied yet");
    w.app.event(PROPS, alt("a"), &mut ctx());
    let task = units::NewTask {
        run_missed: true,
        ..was.clone()
    };
    let (sent, edit) = (w.sent(), Cmd::Edit { timer, was, task });
    assert_eq!((sent, lit(&w)), (vec![edit], false));
    w.tell(listed());
    assert!(
        !missed(&w).0,
        "the manager's word when the edit was refused"
    );
    std::fs::remove_file(&ours.file).unwrap();
    w.app.event(PROPS, alt("m"), &mut ctx());
    w.app.event(PROPS, key(keysym::RETURN, None), &mut ctx());
    let titles: Vec<String> = w.app.children().into_iter().map(|c| c.title).collect();
    assert_eq!(titles, ["Scheduled Tasks"], "the box that says why");
    assert_eq!(
        w.sent(),
        [Cmd::Refresh],
        "its files are not as New Task wrote them"
    );
}

#[test]
fn the_window_opens_wide_enough_for_every_column() {
    for pct in [100, 200] {
        let theme = reprisekit::theme::Theme::default().with_text_size(pct);
        let mut ctx = test_ctx(theme, CLIENT);
        ctx.text_size = pct;
        ctx.size = ctx.forms().text.size(CLIENT);
        let mut w = window();
        w.tell(Update::Tasks(Ok(vec![backup(); 60])));
        let lay = w.app.list.layout(w.app.list_rect(&ctx), &ctx);
        assert!(lay.scrollbar.is_some(), "60 rows scroll at {pct}%");
        assert!(
            lay.hscroll.is_none() && lay.total_w <= lay.body.width,
            "every column shows at {pct}%: {} of {} px",
            lay.total_w,
            lay.body.width
        );
    }
}

#[test]
fn a_kept_size_too_narrow_for_the_columns_opens_at_the_width_that_fits_them() {
    for pct in [100, 200] {
        let theme = reprisekit::theme::Theme::default().with_text_size(pct);
        let mut ctx = test_ctx(theme, (600, 300));
        ctx.text_size = pct;
        let fit = ctx.forms().text.size(CLIENT).0;
        let mut w = window();
        let first = w.app.event(MAIN, Event::Resized, &mut ctx);
        assert_eq!(first.size, Some((fit, 300)), "at {pct}%");
        ctx.size = (500, 300);
        let later = w.app.event(MAIN, Event::Resized, &mut ctx);
        assert_eq!(later.size, None, "a later resize is the user's");
    }
    let mut ctx = test_ctx(reprisekit::theme::Theme::default(), (1200, 700));
    let wide = window().app.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(wide.size, None, "a wider kept size stays");
}

#[test]
fn the_last_run_seen_stays_once_the_manager_unloads_the_service() {
    const S: u64 = 1_000_000;
    let mut w = window();
    let ran = Task {
        last: Some(2_000_000_000 * S),
        result: "exit-code".into(),
        exit_code: libc::CLD_EXITED,
        exit_status: 3,
        ..backup()
    };
    w.tell(Update::Tasks(Ok(vec![ran.clone()])));
    let unloaded = Task {
        timer_state: "inactive".into(),
        service_state: String::new(),
        description: String::new(),
        last: Some(1_900_000_000 * S),
        result: String::new(),
        exit_code: 0,
        exit_status: 0,
        ..backup()
    };
    w.tell(Update::Tasks(Ok(vec![unloaded.clone()])));
    let t = &w.app.tasks[0];
    assert_eq!(t.last, ran.last, "the service's start, not the timer's");
    assert_eq!(t.result_text(), "Exited with status 3");
    assert_eq!(
        w.app.list.view.rows.cells[0][3],
        model::when(ran.last.unwrap(), false)
    );
    let fired = Task {
        last: Some(2_100_000_000 * S),
        ..unloaded
    };
    w.tell(Update::Tasks(Ok(vec![fired.clone()])));
    assert_eq!(w.app.tasks[0].last, fired.last, "a later trigger wins");
}

#[test]
fn a_run_from_the_journal_fills_its_tasks_row_and_stays() {
    const S: u64 = 1_000_000;
    let mut w = window();
    let other = Task {
        timer: "other.timer".into(),
        service: "other.service".into(),
        ..backup()
    };
    let listed = || Update::Tasks(Ok(vec![other.clone(), backup()]));
    w.tell(listed());
    w.pick("backup.timer");
    let read = |w: &Window| {
        let t = w.app.picked().expect("the pick stays");
        let cells = &w.app.list.view.rows.cells[1];
        (cells[3].clone(), cells[4].clone(), t.result_text())
    };
    let none = || (String::new(), String::new(), String::new());
    for _ in 0..2 {
        assert_eq!(read(&w), none(), "nothing until the journal answers");
        w.tell(listed());
    }
    let run = model::Run {
        at: 2_000_000_000 * S,
        result: "exit-code".into(),
        exit_code: libc::CLD_EXITED,
        exit_status: 3,
    };
    w.tell(Update::LastRun("backup.timer".into(), Some(run.clone())));
    for _ in 0..2 {
        let t = w.app.picked().expect("the pick stays");
        assert_eq!(
            (t.timer.as_str(), t.run()),
            ("backup.timer", Some(run.clone()))
        );
        assert_eq!(t.status(), "Failed");
        assert_eq!(w.app.list.view.rows.cells[1][3], model::when(run.at, false));
        assert_eq!(w.app.tasks[0].last, other.last);
        w.tell(listed());
    }
    w.tell(Update::Tasks(Err("no answer".into())));
    w.tell(Update::LastRun("other.timer".into(), Some(run)));
    assert!(
        w.app.unanswered.is_some(),
        "the manager still does not answer"
    );
}

#[test]
fn runs_read_by_now_move_their_rows_at_once_and_a_task_with_none_reads_never() {
    let mut w = window();
    let tasks = ["a", "b", "c"].map(|name| Task {
        timer: format!("{name}.timer"),
        description: name.into(),
        ..backup()
    });
    w.tell(Update::Tasks(Ok(tasks.to_vec())));
    w.app.sort_by(3);
    w.pick("b.timer");
    let names = |w: &Window| -> Vec<String> {
        let cells = w.app.list.view.rows.cells.iter();
        cells.map(|c| c[0].clone()).collect()
    };
    assert_eq!(names(&w), ["a", "b", "c"]);
    for (timer, at) in [
        ("a.timer", Some(3)),
        ("b.timer", Some(2)),
        ("c.timer", None),
    ] {
        let run = at.map(|at| model::Run {
            at,
            ..Default::default()
        });
        let update = Update::LastRun(timer.into(), run);
        w.updates.send(update).unwrap();
    }
    w.app.wake();
    assert_eq!(names(&w), ["c", "b", "a"]);
    assert_eq!(w.app.picked().unwrap().timer, "b.timer");
    let c = &w.app.list.view.rows.cells[0];
    assert_eq!(c[3..], ["Never", "Ready"]);
}

#[test]
fn the_menu_key_and_shift_f10_open_the_picked_tasks_menu() {
    let mut w = window();
    w.list(vec![backup(), cleanup()]);
    w.pick("backup.timer");
    let mut opens = |sym, shift| {
        let Event::Key(mut k) = key(sym, None) else {
            unreachable!()
        };
        k.mods.shift = shift;
        w.app.event(MAIN, Event::Key(k), &mut ctx());
        w.app.popup.take().is_some()
    };
    assert!(opens(keysym::MENU, false));
    assert!(opens(keysym::F10, true));
    assert!(!opens(keysym::F10, false));
}

#[test]
fn stop_stops_a_running_task() {
    let mut w = window();
    let running = Task {
        service_state: "active".into(),
        ..backup()
    };
    w.tell(Update::Tasks(Ok(vec![running, cleanup()])));
    w.pick("cleanup.timer");
    assert!(!enabled(&w.app, STOP), "cleanup is not running");
    w.pick("backup.timer");
    assert!(enabled(&w.app, STOP));
    w.press(STOP);
    assert_eq!(w.sent(), [Cmd::Stop("backup.service".into())]);
}

#[test]
fn while_run_greys_under_the_keyboard_the_reader_stays_off_the_list() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup()])));
    w.pick("backup.timer");
    let reader_focus = |app: &mut SchedTasks| {
        let mut tree = Tree::window("Scheduled Tasks", CLIENT);
        repriseapp::Extended::access(app, MAIN, &mut tree, &ctx());
        tree.focus()
    };
    assert_ne!(reader_focus(&mut w.app), ACCESS_ROOT, "the list has it");
    w.app.form.focus_id(RUN);
    let running = Task {
        service_state: "active".into(),
        ..backup()
    };
    w.tell(Update::Tasks(Ok(vec![running])));
    assert!(w.app.form.parked());
    assert_eq!(reader_focus(&mut w.app), ACCESS_ROOT);
}

#[test]
fn view_output_shows_the_services_journal_read_only() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup(), cleanup()])));
    assert!(!enabled(&w.app, VIEW_OUTPUT), "greyed with nothing picked");
    w.pick("backup.timer");
    w.press(VIEW_OUTPUT);
    assert_eq!(w.sent(), [Cmd::Output(latest("backup.service"))]);
    let titles: Vec<String> = w.app.children().into_iter().map(|c| c.title).collect();
    assert_eq!(titles, ["Copy the photos Output"]);
    let text = |w: &Window| w.app.output.as_ref().unwrap().text();
    assert_eq!(text(&w), "Reading the journal...");
    w.tell(Update::Output(
        latest("cleanup.service"),
        Ok("not this one".into()),
    ));
    assert_eq!(text(&w), "Reading the journal...", "another unit's lines");
    w.tell(Update::Output(
        latest("backup.service"),
        Ok(r#"{"__REALTIME_TIMESTAMP":"1764126001000000","MESSAGE":"sent 4 files"}"#.into()),
    ));
    let line = format!("{} sent 4 files", model::when(1_764_126_001_000_000, false));
    assert_eq!(text(&w), line);
    let mut ctx = ctx();
    let a = KeyInput {
        sym: 'a' as u32,
        utf8: Some("a".into()),
        mods: Default::default(),
        edit: Some(reprisekit::textedit::EditKey::Insert("a".into())),
    };
    w.app.event(OUTPUT, Event::Key(a), &mut ctx);
    assert_eq!(text(&w), line, "read only");
    w.tell(Update::Output(latest("backup.service"), Ok(" \n".into())));
    assert_eq!(text(&w), "The journal holds no lines for this task yet.");
    w.tell(Update::Output(
        latest("backup.service"),
        Err("No such file or directory (os error 2)".into()),
    ));
    assert_eq!(
        text(&w),
        "The journal could not be read: No such file or directory (os error 2)"
    );
    let mut refresh = || {
        let o = w.app.output.as_mut().unwrap();
        o.event(form::Event::Pressed(output::REFRESH))
    };
    assert!(matches!(refresh(), output::Outcome::Refresh));
    let again = refresh();
    assert!(matches!(again, output::Outcome::None), "one read at a time");
    assert_eq!(text(&w), "Reading the journal...");
    w.app.event(OUTPUT, Event::CloseRequest, &mut ctx);
    assert!(w.app.output.is_none());
}

#[test]
fn a_start_for_a_runs_output_opens_it_once_the_tasks_are_listed() {
    let mut w = window();
    let run = output::Source::new(&made().service, "8ad5d81b5f154701a47dc7732deb907d");
    w.app.want_output = Some(run.clone());
    w.tell(Update::Tasks(Ok(vec![backup(), made()])));
    assert_eq!(w.app.output.as_ref().unwrap().source, run);
    assert_eq!(w.sent(), [Cmd::Output(run.clone())]);
    assert_eq!(w.app.picked().unwrap().timer, made().timer);
    w.tell(Update::Output(latest(&made().service), Ok(String::new())));
    let text = |w: &Window| w.app.output.as_ref().unwrap().text();
    assert_eq!(text(&w), "Reading the journal...", "every run's lines");
    w.app.output = None;
    w.tell(Update::Tasks(Ok(vec![backup(), made()])));
    assert!(w.app.output.is_none(), "only with the first list");

    let mut w = window();
    w.app.want_output = Some(run.clone());
    w.tell(Update::Tasks(Ok(vec![backup()])));
    let o = w.app.output.as_ref().expect("a deleted task's output");
    let shown = (&o.source, o.title());
    assert_eq!(shown, (&run, "reprise-task-back-up Output".into()));
}

#[test]
fn new_task_sends_the_task_and_picks_it_once_listed() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup()])));
    assert!(enabled(&w.app, NEW));
    w.app.open_new();
    let titles: Vec<String> = w.app.children().into_iter().map(|c| c.title).collect();
    assert_eq!(titles, ["New Task"]);
    let d = w.app.new_task.as_mut().unwrap();
    d.form.show_edit_text(newtask::NAME, "Back up");
    d.form.show_edit_text(newtask::PROGRAM, "/bin/sh");
    w.app.event(NEW_TASK, key(keysym::RETURN, None), &mut ctx());
    assert!(w.app.new_task.is_none(), "Enter is Create");
    assert_eq!(
        w.sent(),
        [Cmd::Create {
            task: units::NewTask {
                name: "Back up".into(),
                program: "/bin/sh".into(),
                args: Vec::new(),
                schedule: units::Schedule::Daily { at: (9, 0) },
                run_missed: false,
            },
            taken: vec!["backup.timer".into()],
        }]
    );
    w.tell(Update::Created("reprise-task-back-up.timer".into()));
    w.tell(Update::Tasks(Ok(vec![backup(), made()])));
    assert_eq!(
        w.app.picked().map(|t| t.timer.as_str()),
        Some("reprise-task-back-up.timer"),
        "the new task is picked"
    );
}

#[test]
fn the_calendar_box_covers_new_task_and_ok_fills_its_date() {
    use repriseapp::Extended;
    let mut w = window();
    w.app.open_new();
    let calendar = |w: &mut Window| {
        w.app.date = Some(datepick::DatePick::new(
            (2027, 1, 30),
            (2026, 11, 26),
            reprisekit::controls::calendar::DateNames::english(),
            1,
        ))
    };
    let date = |w: &Window| {
        let form = &w.app.new_task.as_ref().unwrap().form;
        form.edit_text(newtask::DATE).to_string()
    };
    let focus = |w: &mut Window, id| w.app.new_task.as_mut().unwrap().form.focus_id(id);
    let first = date(&w);
    focus(&mut w, newtask::KIND);
    for _ in 0..4 {
        // Daily, Weekdays, Weekly, Monthly, Once.
        w.app.event(NEW_TASK, key(keysym::DOWN, None), &mut ctx());
    }
    focus(&mut w, newtask::CALENDAR);
    w.app.event(NEW_TASK, key(keysym::RETURN, None), &mut ctx());
    assert!(w.app.date.is_some(), "Calendar... opens the box");
    assert_eq!(w.app.parent(DATE), Some(NEW_TASK));
    w.app.event(DATE, key(keysym::ESCAPE, None), &mut ctx());
    assert!(w.app.date.is_none());
    assert_eq!(date(&w), first, "Cancel keeps the date");
    calendar(&mut w);
    w.app.event(DATE, key(keysym::UP, None), &mut ctx());
    w.app.event(DATE, key(keysym::RETURN, None), &mut ctx());
    assert!(w.app.date.is_none());
    assert_eq!(date(&w), "2027-01-23", "Up is a week earlier");
    calendar(&mut w);
    w.app.event(NEW_TASK, Event::CloseRequest, &mut ctx());
    assert!(w.app.date.is_none(), "it closes with New Task");
}

#[test]
fn browse_covers_new_task() {
    let mut w = window();
    w.app.open_new();
    let d = w.app.new_task.as_mut().unwrap();
    let out = d.event(form::Event::Pressed(newtask::BROWSE));
    assert_eq!(out, newtask::Outcome::Browse);
    w.app
        .event(NEW_TASK, Event::Pointer(PointerInput::Leave), &mut ctx());
    let r = w
        .app
        .new_task
        .as_ref()
        .unwrap()
        .form
        .item(newtask::BROWSE)
        .unwrap()
        .rect;
    let mut ctx = ctx();
    for ev in [
        PointerInput::Press {
            x: r.x + 4,
            y: r.y + 4,
            button: BTN_LEFT,
            time: 0,
            mods: Default::default(),
        },
        PointerInput::Release {
            x: r.x + 4,
            y: r.y + 4,
            button: BTN_LEFT,
            mods: Default::default(),
        },
    ] {
        w.app.event(NEW_TASK, Event::Pointer(ev), &mut ctx);
    }
    assert!(w.app.browse.is_some());
    use repriseapp::Extended;
    assert_eq!(w.app.parent(BROWSE), Some(NEW_TASK));
    w.app.event(NEW_TASK, Event::CloseRequest, &mut ctx);
    assert!(w.app.browse.is_none(), "Browse leaves with New Task");
}

#[test]
fn the_ready_copy_picks_the_folder_then_its_place_and_fills_the_task() {
    let t = tempfile::tempdir().expect("a temp dir");
    let [letters, stick] = ["Letters", "STICK"].map(|n| t.path().join(n));
    for d in [&letters, &stick] {
        std::fs::create_dir(d).expect("mkdir");
    }
    let mut w = window();
    w.app.open_new();
    let new = w.app.new_task.take().expect("New Task is up");
    w.app.new_task = Some(new.with_helper("/usr/bin/reprise-schedtasks".as_ref()));
    let mut ctx = ctx();
    w.app.browse_for(Picks::CopyFrom, newtask::home, &ctx);
    for (title, folder) in [
        ("Choose the Folder to Copy", &letters),
        ("Choose Where the Copy Goes", &stick),
    ] {
        let child = w.app.children().into_iter().find(|c| c.id == BROWSE);
        assert_eq!(child.expect("the box is up").title, title);
        let d = w.app.browse.as_mut().expect("the box is up");
        assert_eq!(d.mode(), DlgMode::Folder);
        d.type_file_name(&folder.display().to_string());
        w.app.event(BROWSE, key(keysym::RETURN, None), &mut ctx);
    }
    assert!(w.app.browse.is_none());
    let form = &w.app.new_task.as_ref().expect("New Task stays").form;
    let args = units::split_args(form.edit_text(newtask::ARGS)).expect("whole quotes");
    let job = foldercopy::Job::wanted(&args);
    assert_eq!(job, Some(foldercopy::Job::new(&letters, &stick)));
    assert_eq!(form.edit_text(newtask::NAME), "Copy Letters to STICK");
}

#[test]
fn delete_asks_first_and_only_for_a_task_new_task_made() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup(), made()])));
    w.pick("backup.timer");
    assert!(!enabled(&w.app, DELETE), "a timer New Task did not make");
    w.app.act(Act::Delete);
    assert!(w.app.asking.win().is_none());
    w.pick("reprise-task-back-up.timer");
    assert!(enabled(&w.app, DELETE));
    w.press(DELETE);
    let question = w.app.asking.win().expect("Delete asks");
    let (b, _) = w.app.asking.up().unwrap();
    assert_eq!(
        b.fields.text,
        "Delete the task 'Back up'? Its timer and service (reprise-task-back-up.timer) are stopped and their files removed."
    );
    assert_eq!(w.sent(), [], "nothing before the answer");
    w.app.event(question, key(keysym::RETURN, None), &mut ctx());
    assert_eq!(w.sent(), [], "Enter is Cancel");
    w.press(DELETE);
    let question = w.app.asking.win().unwrap();
    w.app
        .event(question, key('d' as u32, Some("d")), &mut ctx());
    assert_eq!(w.sent(), [Cmd::Delete("reprise-task-back-up.timer".into())]);
}

#[test]
fn the_delete_key_in_the_list_asks_to_delete_a_task_new_task_made() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup(), made()])));
    w.app.form.set_focus(None);
    w.pick("backup.timer");
    w.app.event(MAIN, key(keysym::DELETE, None), &mut ctx());
    assert!(w.app.children().is_empty(), "not a task New Task made");
    w.pick("reprise-task-back-up.timer");
    w.app.form.focus_id(PROPERTIES);
    w.app.event(MAIN, key(keysym::DELETE, None), &mut ctx());
    assert!(w.app.children().is_empty(), "a button has the keyboard");
    w.app.form.set_focus(None);
    w.app.event(MAIN, key(keysym::DELETE, None), &mut ctx());
    let titles: Vec<String> = w.app.children().into_iter().map(|c| c.title).collect();
    assert_eq!(titles, ["Delete Task"]);
    assert_eq!(w.sent(), [], "only asked");
    let (mut w, mut ctx) = in_glass(vec![made()]);
    w.pick("reprise-task-back-up.timer");
    let lay = w.app.bar_layout(&ctx);
    w.app.cmdbar.take_focus(&lay, false);
    assert!(w.app.cmdbar.focused());
    w.app.event(MAIN, key(keysym::DELETE, None), &mut ctx);
    assert!(
        w.app.children().is_empty(),
        "a command bar button has the keyboard"
    );
}

#[test]
fn edit_opens_new_task_on_a_task_it_wrote_and_sends_the_change() {
    let tmp = tempfile::tempdir().unwrap();
    let folders = units::Folders {
        own: tmp.path().into(),
        search: vec![],
        runs: None,
    };
    let task = units::NewTask {
        name: "Back up".into(),
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "echo hi".into()],
        schedule: units::Schedule::Weekly { day: 2, at: (3, 0) },
        run_missed: false,
    };
    let timer = units::write(&folders, &task, &[], None).unwrap();
    let mut w = window();
    let ours = Task {
        file: tmp.path().join(&timer).to_string_lossy().into_owned(),
        ..made()
    };
    w.tell(Update::Tasks(Ok(vec![backup(), ours])));
    w.pick("backup.timer");
    assert!(!enabled(&w.app, EDIT), "a timer New Task did not make");
    w.pick(&timer);
    w.press(EDIT);
    let titles: Vec<String> = w.app.children().into_iter().map(|c| c.title).collect();
    assert_eq!(titles, ["Edit Task"]);
    let d = w.app.new_task.as_mut().unwrap();
    d.form.show_edit_text(newtask::NAME, "Back up weekly");
    w.app.event(NEW_TASK, key(keysym::RETURN, None), &mut ctx());
    assert!(w.app.new_task.is_none(), "Enter is OK");
    let changed = units::NewTask {
        name: "Back up weekly".into(),
        ..task.clone()
    };
    assert_eq!(
        w.sent(),
        [Cmd::Edit {
            timer,
            was: task,
            task: changed
        }]
    );
}

#[test]
fn new_task_and_edit_refuse_the_names_of_the_tasks_listed() {
    let tmp = tempfile::tempdir().unwrap();
    let folders = units::Folders {
        own: tmp.path().into(),
        search: vec![],
        runs: None,
    };
    let task = units::NewTask {
        name: "Back up".into(),
        program: "/bin/sh".into(),
        args: Vec::new(),
        schedule: units::Schedule::Hourly,
        run_missed: false,
    };
    let timer = units::write(&folders, &task, &[], None).unwrap();
    let mut w = window();
    let ours = Task {
        file: tmp.path().join(&timer).to_string_lossy().into_owned(),
        ..made()
    };
    w.tell(Update::Tasks(Ok(vec![backup(), ours])));
    let refused = |w: &mut Window, name: &str| {
        let d = w.app.new_task.as_mut().unwrap();
        d.form.show_edit_text(newtask::NAME, name);
        d.form.show_edit_text(newtask::PROGRAM, "/bin/sh");
        d.task().err()
    };
    let taken = Some("Another task already has this name.".to_string());
    w.app.act(Act::New);
    assert_eq!(refused(&mut w, "Copy the photos"), taken);
    assert_eq!(refused(&mut w, "Back up"), taken);
    assert_eq!(refused(&mut w, "Back up 2"), None);
    w.app.new_task = None;
    w.pick(&timer);
    w.app.act(Act::Edit);
    assert_eq!(refused(&mut w, "Copy the photos"), taken);
    assert_eq!(refused(&mut w, "Back up"), None, "its own name");
}

#[test]
fn edit_on_files_changed_by_hand_says_so() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![made()])));
    w.pick("reprise-task-back-up.timer");
    w.app.act(Act::Edit);
    assert!(w.app.new_task.is_none());
    let text = &w.app.note.shown().expect("a note").fields.text;
    assert_eq!(
        text,
        "The files of the task 'Back up' were changed outside Scheduled Tasks, so it cannot be edited here."
    );
}

#[test]
fn a_refusal_is_told_in_a_box() {
    let mut w = window();
    w.tell(Update::Refused(
        Cmd::Run("backup.service".into()),
        "Unit backup.service not found.".into(),
    ));
    let children = w.app.children();
    assert_eq!(children.len(), 1, "the error box");
    assert_eq!(children[0].title, "Scheduled Tasks");
}

#[test]
fn a_refused_task_comes_back_as_it_was_typed_under_the_reason() {
    use repriseapp::Extended;
    let task = |name: &str| units::NewTask {
        name: name.into(),
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "echo hi".into()],
        schedule: units::Schedule::Weekly { day: 2, at: (3, 0) },
        run_missed: false,
    };
    let (timer, was, typed) = (made().timer, task("Back up"), task("Back up 2"));
    let edit = |task: &units::NewTask| Cmd::Edit {
        timer: timer.clone(),
        was: was.clone(),
        task: task.clone(),
    };
    let create = || Cmd::Create {
        task: typed.clone(),
        taken: Vec::new(),
    };
    let ticked_in_properties = units::NewTask {
        run_missed: true,
        ..was.clone()
    };
    let editing = Some((timer.clone(), was.clone()));
    for (cmd, back) in [
        (create(), Some((None, typed.clone()))),
        (edit(&typed), Some((editing, typed.clone()))),
        (edit(&ticked_in_properties), None),
    ] {
        let mut w = window();
        w.tell(Update::Tasks(Ok(vec![backup(), made()])));
        w.tell(Update::Refused(cmd.clone(), "The disk is full.".into()));
        let open = (w.app.new_task.as_ref()).map(|b| (b.editing.clone(), b.task().unwrap()));
        assert_eq!(open, back, "{cmd:?}");
        let note = w.app.note.win().expect("the reason");
        let over = open.map_or(MAIN, |_| NEW_TASK);
        assert_eq!(w.app.parent(note), Some(over), "{cmd:?}");
        w.app.event(NEW_TASK, Event::CloseRequest, &mut ctx());
        assert_eq!(w.app.note.is_shown(), over == MAIN, "{cmd:?}");
    }
    let mut w = window();
    w.app.open_new();
    let b = w.app.new_task.as_mut().unwrap();
    b.form.show_edit_text(newtask::NAME, "Clean");
    w.tell(Update::Refused(create(), "The disk is full.".into()));
    let b = w.app.new_task.as_ref().unwrap();
    assert_eq!(b.form.edit_text(newtask::NAME), "Clean", "another one open");
}

#[test]
fn a_failed_edit_says_whether_the_files_changed() {
    let timer = "reprise-task-back-up.timer".to_string();
    let task = units::NewTask {
        name: "Back up".into(),
        program: "/bin/sh".into(),
        args: Vec::new(),
        schedule: units::Schedule::Hourly,
        run_missed: false,
    };
    let edit = Cmd::Edit {
        timer: timer.clone(),
        was: task.clone(),
        task,
    };
    let why = || "Access denied".to_string();
    for (update, want) in [
        (
            Update::Refused(edit, why()),
            "reprise-task-back-up.timer was not changed: Access denied",
        ),
        (
            Update::Unloaded(timer, why()),
            "reprise-task-back-up.timer was changed, but the service manager has not taken the change: Access denied",
        ),
    ] {
        let mut w = window();
        w.tell(update);
        assert_eq!(w.app.note.shown().expect("a box").fields.text, want);
    }
}

fn drawn() -> Vec<(String, Canvas)> {
    let mut w = window();
    w.list(vec![backup(), cleanup()]);
    w.pick("backup.timer");
    w.app.act(Act::Properties);
    w.app.act(Act::Output);
    let new = newtask::NewTaskBox::new(|| (2026, 11, 26, 10, 30), false);
    w.app.new_task = Some(new.with_helper("/usr/bin/reprise-schedtasks".as_ref()));
    w.app.date = Some(datepick::DatePick::new(
        (2026, 11, 27),
        (2026, 11, 26),
        reprisekit::controls::calendar::DateNames::english(),
        1,
    ));
    // The local time zone moves a journal time, so the pin shows fixed lines.
    let o = w.app.output.as_mut().unwrap();
    o.put("2026-11-26 3:00 sent 4 files\n2026-11-26 3:00 Finished.");
    let mut out = Vec::new();
    use reprisekit::interface::Interface;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i);
        let mut c = Canvas::new(CLIENT.0 as u32, CLIENT.1 as u32);
        let ctx = test_ctx(theme.clone(), CLIENT);
        w.app.adopt(&ctx.forms());
        w.app.flow(&ctx);
        w.app.draw_main(&mut c, &ctx);
        out.push((format!("window {i:?}"), c));
        let mut c = Canvas::new(props::CLIENT.0 as u32, props::CLIENT.1 as u32);
        w.app
            .draw_props(&mut c, &test_ctx(theme.clone(), props::CLIENT));
        out.push((format!("properties {i:?}"), c));
        let mut c = Canvas::new(output::CLIENT.0 as u32, output::CLIENT.1 as u32);
        w.app
            .draw_output(&mut c, &test_ctx(theme.clone(), output::CLIENT));
        out.push((format!("output {i:?}"), c));
        let mut c = Canvas::new(newtask::CLIENT.0 as u32, newtask::CLIENT.1 as u32);
        w.app
            .draw_new_task(&mut c, &test_ctx(theme.clone(), newtask::CLIENT));
        out.push((format!("new task {i:?}"), c));
        let mut c = Canvas::new(datepick::CLIENT.0 as u32, datepick::CLIENT.1 as u32);
        w.app.draw_date(&mut c, &test_ctx(theme, datepick::CLIENT));
        out.push((format!("date {i:?}"), c));
    }
    out
}

use reprisekit::pins::fnv;

#[test]
fn the_window_and_its_properties_sit_on_their_pixels_in_every_look() {
    reprisekit::pins::fonts();
    let got: Vec<(String, u64)> = drawn().iter().map(|(k, c)| (k.clone(), fnv(c))).collect();
    let file = reprisekit::crate_dir!().join("tests/pins/window.txt");
    reprisekit::pins::check_file(&file, &got);
}

#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_schedtasks_preview() {
    for (name, c) in drawn() {
        let name = name.to_lowercase().replace(' ', "-");
        reprisekit::raster::write_preview(&c, &format!("schedtasks-{name}.png"));
    }
}

#[test]
fn the_buttons_wrap_inside_a_narrow_window() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for (pct, w) in [(100, 420), (200, 1000)] {
        let theme = reprisekit::theme::Theme::default().with_text_size(pct);
        let mut ctx = test_ctx(theme, (w, 500));
        ctx.text_size = pct;
        let mut win = window();
        win.tell(Update::Tasks(Ok(vec![backup(), cleanup()])));
        let mut c = Canvas::new(w as u32, 500);
        repriseapp::App::draw(&mut win.app, MAIN, &mut c, &ctx);
        let rects: Vec<Rect> = (BUTTON_IDS.iter())
            .map(|id| win.app.form.rect(id).unwrap())
            .collect();
        for (id, r) in BUTTON_IDS.iter().zip(&rects) {
            assert!(
                r.right() <= w,
                "{id} ends at {} in {w} px at {pct}%",
                r.right()
            );
        }
        assert!(rects[7].y > rects[0].y, "Delete wraps at {pct}%");
        let under = rects.iter().map(Rect::bottom).max().unwrap();
        let status = win.app.form.rect(STATUS).unwrap();
        assert!(
            status.y > under,
            "the status line under the buttons at {pct}%"
        );
        assert!(
            win.app.list_rect(&ctx).y > status.y,
            "the list under it at {pct}%"
        );
        got.push((format!("text {pct}, {w} px"), fnv(&c)));
    }
    let file = reprisekit::crate_dir!().join("tests/pins/wrapped.txt");
    reprisekit::pins::check_file(&file, &got);
}

#[test]
fn the_buttons_fit_their_labels() {
    let over = reprisekit::interfaces::form_overflows(|_, _, _| {
        let mut form = Form::new(buttons(false));
        if let Some(Control::Button { label, .. }) = form.item_mut(TOGGLE).map(|i| &mut i.control) {
            *label = tr!("enable");
        }
        vec![
            ("window".to_string(), Form::new(buttons(false))),
            ("enable".to_string(), form),
            (
                "output".to_string(),
                output::Output::new(latest("backup.service"), "Copy the photos", false).form,
            ),
        ]
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

#[test]
fn a_title_click_sorts_by_its_column_and_a_second_flips_keeping_the_pick() {
    let mut w = window();
    w.tell(Update::Tasks(Ok(vec![backup(), cleanup()])));
    w.pick("backup.timer");
    let mut ctx = ctx();
    let r = w.app.list_rect(&ctx);
    let lay = w.app.list.layout(r, &ctx);
    let title = (lay.header.x + 4, lay.header.y + lay.header.height / 2);
    let mut click = |app: &mut SchedTasks| {
        for ev in [
            PointerInput::Press {
                x: title.0,
                y: title.1,
                button: BTN_LEFT,
                time: 0,
                mods: Default::default(),
            },
            PointerInput::Release {
                x: title.0,
                y: title.1,
                button: BTN_LEFT,
                mods: Default::default(),
            },
        ] {
            app.event(MAIN, Event::Pointer(ev), &mut ctx);
        }
    };
    let names = |app: &SchedTasks| -> Vec<String> {
        app.list
            .view
            .rows
            .cells
            .iter()
            .map(|c| c[0].clone())
            .collect()
    };
    click(&mut w.app);
    assert_eq!(names(&w.app), ["cleanup", "Copy the photos"]);
    assert_eq!(w.app.list.view.sort, Some((0, true)));
    assert_eq!(
        w.app.picked().map(|t| t.timer.as_str()),
        Some("backup.timer")
    );
    click(&mut w.app);
    assert_eq!(names(&w.app), ["Copy the photos", "cleanup"]);
    assert_eq!(w.app.list.view.sort, Some((0, false)));
    w.tell(Update::Tasks(Ok(vec![cleanup(), backup()])));
    assert_eq!(
        names(&w.app),
        ["Copy the photos", "cleanup"],
        "a fresh list keeps the order"
    );
}

#[test]
fn the_list_holding_the_keyboard_rings_its_first_row_and_lets_go_of_it_for_a_button() {
    let mut w = window();
    let mut ctx = ctx();
    repriseapp::fake_focus_cues(true);
    w.updates
        .send(Update::Tasks(Ok(vec![backup(), cleanup()])))
        .unwrap();
    w.app.event(MAIN, Event::Wake, &mut ctx);
    repriseapp::fake_focus_cues(false);
    let v = &w.app.list.view;
    assert_eq!((v.selection.focus, v.selection.picked()), (Some(0), None));
    assert!(v.focus_ring, "the first row carries the focus rectangle");
    let mut tree = Tree::window("Scheduled Tasks", CLIENT);
    repriseapp::Extended::access(&mut w.app, MAIN, &mut tree, &ctx);
    let focused = tree.get(tree.focus()).map(|n| n.role());
    assert_eq!(
        focused,
        Some(reprisekit::access::accesskit::Role::ListBoxOption),
        "the reader is on the first row"
    );
    w.app.event(MAIN, key(keysym::TAB, None), &mut ctx);
    assert!(w.app.form.focus().is_some(), "Tab reaches a button");
    assert!(!w.app.list.view.focus_ring, "the list's rectangle goes");
}

#[test]
fn tab_and_shift_tab_past_the_buttons_come_back_to_the_list() {
    let mut w = window();
    let mut ctx = ctx();
    repriseapp::fake_focus_cues(true);
    w.updates
        .send(Update::Tasks(Ok(vec![backup(), cleanup()])))
        .unwrap();
    w.app.event(MAIN, Event::Wake, &mut ctx);
    let new = w.app.form.index_of(NEW);
    for sym in [keysym::TAB, keysym::ISO_LEFT_TAB] {
        w.app.event(MAIN, key(sym, None), &mut ctx);
        assert_eq!(
            w.app.form.focus(),
            new,
            "New Task... is the only live button"
        );
        w.app.event(MAIN, key(sym, None), &mut ctx);
        assert_eq!(
            w.app.form.focus(),
            None,
            "past it the list holds the keyboard"
        );
        assert!(w.app.list.view.focus_ring, "the list's rectangle is back");
    }
    w.app.event(MAIN, key(keysym::DOWN, None), &mut ctx);
    repriseapp::fake_focus_cues(false);
    assert_eq!(w.app.list.selected(), Some(0), "Down picks the ringed row");
}

#[test]
fn the_status_line_ends_inside_the_window_at_every_text_size() {
    use reprisekit::access::accesskit::Role;
    for size in [100, 150] {
        let mut w = window();
        let mut ctx = test_ctx(
            reprisekit::theme::Theme::default().with_text_size(size),
            CLIENT,
        );
        ctx.text_size = size;
        w.updates.send(Update::Tasks(Ok(vec![backup()]))).unwrap();
        w.app.event(MAIN, Event::Wake, &mut ctx);
        let mut tree = Tree::window("Scheduled Tasks", CLIENT);
        repriseapp::Extended::access(&mut w.app, MAIN, &mut tree, &ctx);
        let right = (tree.nodes())
            .filter(|(_, n)| n.role() == Role::Label)
            .filter_map(|(_, n)| n.bounds())
            .map(|b| b.x1 as i32)
            .max()
            .expect("the status line");
        assert!(right <= CLIENT.0, "{size}%: the label ends at {right}");
    }
}
