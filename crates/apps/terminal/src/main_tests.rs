//! The window's tests: tabs, keys and the pointer over real PTYs.

use super::*;
use repriseapp::{BTN_LEFT, BTN_RIGHT, Extended, Mods, PointerInput};
use reprisebus::testbus::until;
use reprisefs::program::Held;
use reprisekit::access::accesskit::Role;
use reprisekit::interface::Interface;
use reprisekit::pins::{fnv, fnv_in};
use reprisekit::textedit::keysym;
use std::path::Path;

fn args(a: &[&str]) -> impl Iterator<Item = OsString> {
    a.iter().map(OsString::from).collect::<Vec<_>>().into_iter()
}

#[test]
fn everything_after_dash_e_is_the_command() {
    assert_eq!(command(args(&[])), None);
    assert_eq!(command(args(&["-e"])), None);
    assert_eq!(
        command(args(&["-e", "top", "-d", "1"])),
        Some(vec!["top".into(), "-d".into(), "1".into()])
    );
    assert_eq!(
        command(args(&["-e", "sh", "-e", "x"])),
        Some(vec!["sh".into(), "-e".into(), "x".into()])
    );
}

#[test]
fn working_directory_names_the_first_tab_s_folder_before_any_dash_e() {
    let dir = |a: &[&str]| working_directory(&argv(a));
    assert_eq!(dir(&["--working-directory=/u v", "-e", "cat"]), Some("/u v".into()));
    assert_eq!(dir(&["-e", "x", "--working-directory=/usr"]), None, "the program's own argument");
    assert_eq!(dir(&["--working-directory="]), None);
}

fn terminal_in(dir: &str) -> Terminal {
    let nowhere = Path::new(NOWHERE);
    let mut t = Terminal {
        dir: Some(dir.into()),
        ..Terminal::with_state(
            Settings::default(),
            Some(argv(&["cat"])),
            nowhere.join("state.toml"),
            100,
        )
    };
    t.config = nowhere.join("terminal.toml");
    t.start(repriseapp::waker());
    t
}

#[test]
fn a_terminal_opens_in_its_working_directory_and_reopens_in_its_tab_s_folder() {
    let t = terminal_in("/usr");
    until("the first tab is in /usr", || {
        t.reopen(MAIN).as_deref() == Some("--working-directory=/usr")
    });
    let here = std::env::current_dir().unwrap();
    let t = terminal_in(NOWHERE);
    let want = format!("--working-directory={}", here.display());
    until("a folder gone opens the inherited one", || {
        t.reopen(MAIN).as_deref() == Some(want.as_str())
    });
}

/// Whether `reply` quits, or the wakes after it do once home has done the jobs a quit waits on.
fn quits(t: &mut Terminal, reply: Reply) -> bool {
    if reply.quit || !t.closing {
        return reply.quit;
    }
    let mut ctx = test_ctx();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !t.event(MAIN, Event::Wake, &mut ctx).quit {
        assert!(std::time::Instant::now() < until, "it never quit");
        std::thread::yield_now();
    }
    true
}

fn test_ctx() -> Ctx {
    Ctx::new(
        Theme::default(),
        TextRenderer::load(&FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::waker(),
    )
    .with_size((800, 600))
}

fn argv(a: &[&str]) -> Vec<OsString> {
    a.iter().map(OsString::from).collect()
}

/// Where the window tests keep their state and settings: nowhere, so a quit saves nothing.
const NOWHERE: &str = "/nonexistent/reprise-terminal-test";

/// A started terminal whose first tab runs `cmd` and whose shell is `/bin/sh`.
fn terminal(cmd: &[&str]) -> Terminal {
    terminal_with(Settings::default(), cmd)
}

/// [`terminal`] with `settings` but for the shell.
fn terminal_with(settings: Settings, cmd: &[&str]) -> Terminal {
    let settings = Settings { shell: "/bin/sh".into(), ..settings };
    let nowhere = Path::new(NOWHERE);
    let mut t = Terminal::with_state(settings, Some(argv(cmd)), nowhere.join("state.toml"), 100);
    t.config = nowhere.join("terminal.toml");
    t.start(repriseapp::waker());
    if let Some(tab) = t.w.tabs.list.first_mut() {
        tab.stand_in_for_shell();
    }
    t
}

fn question(t: &Terminal, root: WinId) -> Option<(Asking, WinId)> {
    let a = t.asks(root)?;
    Some((a.up()?.1.clone(), a.win()?))
}

fn box_win(t: &Terminal) -> WinId {
    question(t, MAIN).expect("a box is up").1
}

fn apply(t: &mut Terminal, edit: impl FnOnce(&mut Settings)) {
    let mut want = t.settings.clone();
    edit(&mut want);
    t.apply(Change::new(t.settings.clone(), want));
}

fn mode(path: &Path, mode: u32) {
    std::fs::set_permissions(path, std::os::unix::fs::PermissionsExt::from_mode(mode)).unwrap();
}

/// Ends the wait in which the box over `root` takes no keys.
fn settle(t: &mut Terminal, root: WinId) {
    let shown = std::time::Instant::now() - form::CONSENT_ARM;
    let b = t.pane_mut(root).and_then(|p| p.asks.up_mut());
    b.expect("a box is up").consent_focused(shown);
}

fn launch(cmd: &[&str]) -> Launch {
    Launch { argv: Some(argv(cmd)), ..Launch::default() }
}

fn key(sym: u32, ctrl: bool, shift: bool) -> Event {
    Event::Key(KeyInput { sym, utf8: None, mods: Mods { ctrl, shift, alt: false }, edit: None })
}

fn centre(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn press(x: i32, y: i32, button: u32) -> Event {
    Event::Pointer(PointerInput::Press { x, y, button, time: 0, mods: Mods::default() })
}

fn pids(t: &Terminal) -> Vec<u32> {
    t.w.tabs.list.iter().map(Tab::pid).collect()
}

#[test]
fn resize_reflows_all_tabs() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["yes"]);
    t.spawn_tab(&launch(&["yes"]), None).unwrap();
    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    for size in [(800, 600), (300, 200), (1000, 700), (120, 90)] {
        ctx.size = size;
        t.event(MAIN, Event::Resized, &mut ctx);
        t.event(MAIN, Event::Wake, &mut ctx);
        let m = termgrid::metrics(&t.font, t.px, 1);
        let (cols, rows) = termgrid::grid_size(&m, chrome::grid_rect(&ctx, false), 1);
        let want = (cols.max(2), rows.max(1));
        for tab in &t.w.tabs.list {
            assert_eq!(tab.size(), want, "every tab takes the {size:?} window's grid");
        }
    }
    let mut c = Canvas::new(120, 90);
    t.draw(MAIN, &mut c, &ctx);
}

#[test]
fn exit_at_once_closes() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["false"]);
    let scheme = t.scheme(&ctx.theme);
    let mut reaped = Vec::new();
    until("false exits", || {
        t.w.tabs.list.iter_mut().for_each(|tab| {
            tab.pump(&scheme);
        });
        reaped = t.reap();
        !reaped.is_empty()
    });
    assert_eq!(reaped, [("false".to_string(), 1)]);
    let reply = t.event(MAIN, Event::Wake, &mut ctx);
    assert!(quits(&mut t, reply));
}

/// Its first tab as `reprise-terminal` with `cmd` after `-e` starts it.
fn started(shell: &str, cmd: Option<&[&str]>) -> Terminal {
    let settings = Settings { shell: shell.into(), ..Settings::default() };
    let nowhere = Path::new(NOWHERE);
    let mut t = Terminal::with_state(settings, cmd.map(argv), nowhere.join("state.toml"), 100);
    t.config = nowhere.join("terminal.toml");
    t.start(repriseapp::waker());
    t
}

fn box_text(t: &Terminal) -> String {
    let (b, _) = t.asks(MAIN).and_then(|a| a.up()).expect("a box is up");
    b.fields.text.clone()
}

#[test]
fn a_first_tab_that_does_not_start_says_why() {
    let mut ctx = test_ctx();
    let missing = "/nonexistent is not installed, or its name is wrong.";
    let mut t = started("/nonexistent", None);
    assert_eq!(t.w.tabs.list.len(), 1, "the login shell runs instead");
    assert!(!t.event(MAIN, Event::Focus(true), &mut ctx).quit);
    let text = box_text(&t);
    assert!(text.starts_with(missing), "{text}");
    assert!(text.contains("login shell runs instead"), "{text}");
    t.event(box_win(&t), key(keysym::RETURN, false, false), &mut ctx);
    assert_eq!((t.w.tabs.list.len(), question(&t, MAIN)), (1, None));

    for close in [
        |t: &Terminal| (box_win(t), key(keysym::RETURN, false, false)),
        |_: &Terminal| (MAIN, Event::CloseRequest),
    ] {
        let mut t = started("/bin/sh", Some(&["/nonexistent", "x"]));
        for ev in [Event::Wake, Event::Resized] {
            assert!(!t.event(MAIN, ev, &mut ctx).quit, "the box is read first");
        }
        t.draw(MAIN, &mut Canvas::new(800, 600), &ctx);
        assert!(t.w.tabs.list.is_empty(), "no shell stands in for a command");
        assert_eq!(box_text(&t), missing);
        let (win, ev) = close(&t);
        let reply = t.event(win, ev, &mut ctx);
        assert!(quits(&mut t, reply), "nothing is left to show");
    }
}

#[test]
fn a_new_tab_whose_shell_does_not_start_says_why_and_keeps_the_open_one() {
    let mut ctx = test_ctx();
    for mut t in [terminal(&["cat"]), captioned(&["cat"])] {
        t.settings.shell = "/nonexistent".into();
        t.event(MAIN, keys(NEW_TAB), &mut ctx);
        assert_eq!((t.w.tabs.list.len(), t.order.as_slice()), (1, &[MAIN][..]));
        let text = box_text(&t);
        assert!(text.contains("open the General tab"), "{text}");
    }
}

#[test]
fn options_keeps_a_shell_that_names_no_program_until_it_does() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    let fill = |t: &mut Terminal, shell| {
        let sheet = &mut t.options.as_mut().unwrap().sheet;
        sheet.pages[0].show_edit_text("shell", shell);
        sheet.open_tab(2);
    };
    t.event(MAIN, key(u32::from(b'<'), true, true), &mut ctx);
    fill(&mut t, "sh -l");
    t.event(OPTIONS, key(keysym::RETURN, false, false), &mut ctx);
    let o = t.options.as_ref().expect("the sheet stays open");
    assert_eq!((o.settings().shell.as_str(), o.sheet.tabs.open), ("sh -l", 0));
    assert_eq!(t.settings.shell, "/bin/sh", "nothing is taken");
    let told = o.told.win().expect("a box says why");
    assert_eq!(t.parent(told), Some(OPTIONS));
    assert_eq!(t.children(&ctx).last().map(|c| c.id), Some(told));
    t.event(told, key(keysym::RETURN, false, false), &mut ctx);

    fill(&mut t, "sh");
    t.event(OPTIONS, key(keysym::RETURN, false, false), &mut ctx);
    assert!(t.options.is_none());
    assert_eq!(t.settings.shell, "sh");
}

#[test]
fn scale_change_resizes_pty() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    let one = t.w.tabs.list[0].size();
    t.follow_scale(MAIN, 2, &mut ctx);
    assert_eq!(t.metrics.0, (2, t.px));
    let m = termgrid::metrics(&t.font, t.px, 2);
    let want = termgrid::grid_size(&m, chrome::grid_rect(&ctx, false), 2);
    assert_eq!(t.metrics.1, m, "the cell is taken again at scale 2");
    assert_eq!(t.w.fitted, Some((want, (m.cell_w, m.cell_h))));
    assert_eq!(t.w.tabs.list[0].size(), want);
    assert!(one.0 > 0 && want.0 > 0);
}

#[test]
fn a_new_window_and_a_clicked_address_start_from_the_reply() {
    // The host starts both with a token asked for on that key or click.
    let mut ctx = test_ctx();
    let line = "see https://example.org/a now";
    let mut t = terminal(&["sh", "-c", &format!("cd / && printf '{line}' && exec cat")]);
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the address shows", || row_text(&t, 0) == line);
    until("the tab is in /", || {
        t.w.tabs.current().and_then(Tab::cwd).as_deref() == Some(Path::new("/"))
    });
    let r = t.event(MAIN, key(0x6e, true, true), &mut ctx);
    assert_eq!((r.spawn, r.spawn_dir), (vec![argv(&["reprise-terminal"])], Some("/".into())));

    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let (x, y) = cell_point(&mut t, &ctx, 6, 0, false);
    let click = |ctrl| PointerInput::Press {
        x,
        y,
        button: BTN_LEFT,
        time: 0,
        mods: Mods { ctrl, ..Mods::default() },
    };
    let r = pointer(&mut t, &mut ctx, click(true));
    assert_eq!(r.spawn, [argv(&["xdg-open", "https://example.org/a"])]);
    let release = PointerInput::Release { x, y, button: BTN_LEFT, mods: Mods::default() };
    pointer(&mut t, &mut ctx, release);
    assert!(pointer(&mut t, &mut ctx, click(false)).spawn.is_empty());
}

#[test]
fn new_tab_inherits_cwd() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["/bin/sh", "-c", "cd / && exec cat"]);
    until("the first tab is in /", || {
        t.w.tabs.current().and_then(Tab::cwd).as_deref() == Some(Path::new("/"))
    });
    assert_eq!(t.new_window(), (argv(&["reprise-terminal"]), Some("/".into())));
    t.event(MAIN, key(0x54, true, true), &mut ctx);
    assert_eq!(t.w.tabs.list.len(), 2, "Ctrl+Shift+T opens a tab");
    assert_eq!(t.w.tabs.strip.open, 1);
    until("the new tab starts in /", || t.w.tabs.list[1].cwd().as_deref() == Some(Path::new("/")));
}

#[test]
fn shortcuts_switch_close_and_zoom() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.event(MAIN, key(0x54, true, true), &mut ctx);
    assert_eq!(t.w.tabs.strip.open, 1);
    t.event(MAIN, key(0xff09, true, false), &mut ctx);
    assert_eq!(t.w.tabs.strip.open, 0, "Ctrl+Tab wraps round");
    t.event(MAIN, key(0xff55, true, false), &mut ctx);
    assert_eq!(t.w.tabs.strip.open, 1, "Ctrl+PgUp goes back");
    t.event(MAIN, key(0xff09, true, true), &mut ctx);
    assert_eq!(t.w.tabs.strip.open, 0, "Ctrl+Shift+Tab goes back");
    let px = t.px;
    t.event(MAIN, key(0x3d, true, false), &mut ctx);
    assert_eq!(t.px, px + 1);
    t.event(MAIN, key(0x2d, true, false), &mut ctx);
    t.event(MAIN, key(0x2d, true, false), &mut ctx);
    assert_eq!(t.px, px - 1);
    t.event(MAIN, key(0x30, true, false), &mut ctx);
    assert_eq!(t.px, px);
    assert!(t.event(MAIN, key(0x56, true, true), &mut ctx).paste);
    assert!(t.event(MAIN, Event::Pasted("x".into()), &mut ctx).redraw);
    assert!(!t.event(MAIN, key(0x57, true, true), &mut ctx).quit);
    assert_eq!(t.w.tabs.list.len(), 1);
    let reply = t.event(MAIN, key(0x57, true, true), &mut ctx);
    assert!(quits(&mut t, reply), "the last tab closes the window");
}

#[test]
fn middle_click_closes_tab() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    let keep = [pids(&t)[0], pids(&t)[2]];
    let (x, y) = centre(t.chrome_layout(&ctx).strip.tabs[1]);
    t.event(MAIN, press(x, y, 0x112), &mut ctx);
    assert_eq!(pids(&t), keep);
    assert!(question(&t, MAIN).is_none());
}

#[test]
fn closing_a_busy_tab_asks_first() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&launch(&["/bin/sh", "-i"]), None).unwrap();
    t.w.tabs.list[1].write(b"sleep 30\n".as_slice().into());
    until("sleep holds the foreground", || t.w.tabs.list[1].busy());
    assert!(!t.w.tabs.list[0].busy(), "cat is the tab's own program");
    let (x, y) = centre(t.chrome_layout(&ctx).strip.tabs[1]);
    t.event(MAIN, press(x, y, 0x112), &mut ctx);
    assert_eq!(t.w.tabs.list.len(), 2);
    assert_eq!(t.children(&ctx).first().map(|c| c.id), Some(box_win(&t)));
    t.event(box_win(&t), key(keysym::RETURN, false, false), &mut ctx);
    assert_eq!(t.w.tabs.list.len(), 1);
    assert!(t.children(&ctx).is_empty());

    t.spawn_tab(&launch(&["/bin/sh", "-i"]), None).unwrap();
    t.w.tabs.list[1].write(b"sleep 30\n".as_slice().into());
    until("sleep holds the foreground", || t.w.tabs.list[1].busy());
    assert!(!t.event(MAIN, Event::CloseRequest, &mut ctx).quit);
    assert!(question(&t, MAIN).is_some(), "closing the window asks too");
    t.event(box_win(&t), key(keysym::ESCAPE, false, false), &mut ctx);
    assert!(question(&t, MAIN).is_none());
    assert_eq!(t.w.tabs.list.len(), 2);
}

/// A tab on host `box` from the New Tab menu, with `cmd` in place of `ssh`.
fn host_tab(cmd: &[&str]) -> Launch {
    let mut l = newtab::launch(&Choice::Ssh("box".into()), &Settings::default());
    let argv = l.argv.as_mut().unwrap();
    argv.truncate(argv.len() - 3);
    argv.extend(cmd.iter().map(OsString::from));
    l
}

fn screen(t: &Terminal, tab: usize) -> String {
    let mut snap = Snapshot::new(0, 0, Color::rgb(0, 0, 0), Color::rgb(0, 0, 0));
    t.w.tabs.list[tab].snapshot(&t.scheme(&Theme::default()), None, &mut snap);
    let rows: Vec<String> = (0..snap.rows).map(|r| snap.row_text(r)).collect();
    rows.join("\n")
}

#[test]
fn a_host_that_fails_keeps_its_tab_until_enter() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&host_tab(&["sh", "-c", "echo no route; exit 255"]), None).unwrap();
    until("the wait shows", || {
        t.event(MAIN, Event::Wake, &mut ctx);
        screen(&t, 1).contains("Press Enter to close")
    });
    let shown = screen(&t, 1);
    assert!(shown.starts_with("no route") && shown.contains("status 255"), "{shown}");
    assert!(!t.w.tabs.list[1].busy(), "a wait asks nothing");
    t.w.tabs.list[1].write(b"\r".as_slice().into());
    until("Enter closes the tab", || {
        t.event(MAIN, Event::Wake, &mut ctx);
        t.w.tabs.list.len() == 1
    });
}

#[test]
fn a_host_s_tab_asks_first_while_its_session_runs() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&host_tab(&["cat"]), None).unwrap();
    until("the session runs", || t.w.tabs.list[1].busy());
    assert!(tab::any_busy(), "it holds off a log off");
    let (x, y) = centre(t.chrome_layout(&ctx).strip.tabs[1]);
    t.event(MAIN, press(x, y, 0x112), &mut ctx);
    let pid = t.w.tabs.list[1].pid();
    assert_eq!(question(&t, MAIN).map(|(what, _)| what), Some(Asking::Tab(pid)));
}

#[test]
fn a_profile_s_shell_counts_as_the_tab_s() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    let profile = |name: &str, command: &str| settings::Profile {
        name: name.into(),
        command: command.into(),
    };
    t.settings.profiles = vec![
        profile("Work", "bash --norc --noprofile -i"),
        profile("Files", "env -C /etc sleep 30"),
        profile("Broken", "false"),
    ];
    t.new_tab(&Choice::Profile(0));
    // An interactive shell under the wrapper leads a process group of its own.
    let tab = |t: &Terminal, does: &str| {
        t.w.tabs.list[1].write(format!("{does}\n").into_bytes().into());
    };
    until("bash leads the foreground", || {
        let shell = t.w.tabs.list[1].dir();
        tab(&t, "cd /usr");
        shell.as_deref() == Some(Path::new("/usr"))
    });
    t.w.tabs.list[1].fg_tick();
    assert!(!t.w.tabs.list[1].busy());
    assert_eq!(t.w.tabs.list[1].title(), "Work");
    assert_eq!(t.w.tabs.list[1].cwd().as_deref(), Some(Path::new("/usr")));
    tab(&t, "sleep 30");
    until("sleep holds the foreground", || t.w.tabs.list[1].busy());
    assert_eq!(t.w.tabs.list[1].dir().as_deref(), Some(Path::new("/usr")));

    // Any other program shares the wrapper's group.
    t.new_tab(&Choice::Profile(1));
    until("a tab opened from it starts in the program's folder", || {
        t.w.tabs.list[2].cwd().as_deref() == Some(Path::new("/etc"))
    });
    assert!(t.w.tabs.list[2].busy(), "it may hold unsaved work");

    t.new_tab(&Choice::Profile(2));
    until("the wait shows and asks nothing", || {
        t.event(MAIN, Event::Wake, &mut ctx);
        screen(&t, 3).contains("Press Enter to close") && !t.w.tabs.list[3].busy()
    });
}

#[test]
fn a_command_after_e_asks_first_unless_it_is_a_shell_at_its_prompt() {
    // As Explorer opens a launcher's program.
    let held = |cmd: &str| reprisefs::program::held("x", Held::Launcher, argv(&[cmd]));
    let dir = tempfile::tempdir().unwrap();
    // The kernel cuts it inside a letter.
    let long = dir.path().join("Калькулятор");
    std::os::unix::fs::symlink("/bin/sh", &long).unwrap();
    for (cmd, asks, shows) in [
        (argv(&["cat"]), true, ""),
        (argv(&["/bin/sh", "-c", "cat; true"]), true, ""),
        (argv(&[long.to_str().unwrap(), "-c", "cat; true"]), true, ""),
        (argv(&["/bin/sh", "-c", "(echo here; read x); true"]), true, "here"),
        (held("cat"), true, ""),
        (held("false"), false, "Press Enter to close"),
        (argv(&["/bin/sh", "-i"]), false, "$"),
    ] {
        let mut ctx = test_ctx();
        let mut t = in_dir(Path::new(NOWHERE), Settings::default());
        t.cmd = Some(cmd.clone());
        t.start(repriseapp::waker());
        until("the program is under way", || {
            t.event(MAIN, Event::Wake, &mut ctx);
            screen(&t, 0).contains(shows) && t.w.tabs.list[0].busy() == asks
        });
        let quits = t.event(MAIN, Event::CloseRequest, &mut ctx).quit;
        let asked = question(&t, MAIN).is_some();
        assert_eq!((quits, asked), (!asks, asks), "{cmd:?}");
    }
}

#[test]
fn tab_drag_never_moves_window() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    let before = pids(&t);
    let lay = t.chrome_layout(&ctx);
    let (x0, y) = centre(lay.strip.tabs[0]);
    let x1 = lay.strip.tabs[1].right() + 10;
    let mut replies = vec![t.event(MAIN, press(x0, y, BTN_LEFT), &mut ctx)];
    for x in [x0 + 2, x0 + 30, x1] {
        replies.push(t.event(MAIN, Event::Pointer(PointerInput::Motion { x, y }), &mut ctx));
        assert!(t.w.tabs.strip.dragging.is_some() || x == x0 + 2, "dragging past the threshold");
    }
    replies.push(t.event(
        MAIN,
        Event::Pointer(PointerInput::Release { x: x1, y, button: BTN_LEFT, mods: Mods::default() }),
        &mut ctx,
    ));
    assert_eq!(pids(&t), [before[1], before[0]]);
    assert_eq!(t.w.tabs.strip.open, 1);
    assert!(t.w.tabs.strip.dragging.is_none());
    for r in replies {
        assert!(!r.resize && r.start_drag.is_none() && !r.quit, "{r:?}");
    }
}

#[test]
fn the_add_button_and_its_menu_open_tabs() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    let lay = t.chrome_layout(&ctx);
    let (x, y) = centre(lay.strip.add);
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    let release = PointerInput::Release { x, y, button: BTN_LEFT, mods: Mods::default() };
    t.event(MAIN, Event::Pointer(release), &mut ctx);
    assert_eq!(t.w.tabs.list.len(), 2, "+ opens the shell");
    let lay = t.chrome_layout(&ctx);
    let (x, y) = centre(lay.strip.menu);
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    assert!(t.w.chrome.menu.is_some());
    t.event(MAIN, key(keysym::DOWN, false, false), &mut ctx);
    t.event(MAIN, key(keysym::RETURN, false, false), &mut ctx);
    assert!(t.w.chrome.menu.is_none());
    assert_eq!(t.w.tabs.list.len(), 3, "its first row opens the shell");
    assert_eq!(t.w.tabs.list[2].program(), "sh");
}

#[test]
fn the_new_tab_menu_has_menu_item_nodes_and_focus_follows_the_highlight() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    let lay = t.chrome_layout(&ctx);
    let (x, y) = centre(lay.strip.menu);
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    let mut tree = Tree::window("Terminal", ctx.size);
    t.access(MAIN, &mut tree, &ctx);
    let menu = tree.focus();
    assert_eq!(tree.get(menu).map(|n| n.role()), Some(Role::Menu));
    let row = tree.find(Role::MenuItem, "sh").expect("the shell row is a menu item");
    t.event(MAIN, key(keysym::DOWN, false, false), &mut ctx);
    let mut tree = Tree::window("Terminal", ctx.size);
    t.access(MAIN, &mut tree, &ctx);
    assert_eq!(tree.focus(), row, "Down focuses the shell row");
    t.event(MAIN, key(keysym::ESCAPE, false, false), &mut ctx);
    let mut tree = Tree::window("Terminal", ctx.size);
    t.access(MAIN, &mut tree, &ctx);
    assert_eq!(tree.find(Role::MenuItem, "sh"), None);
    assert_eq!(tree.get(tree.focus()).map(|n| n.role()), Some(Role::Terminal));
}

#[test]
fn the_new_tab_menu_opens_while_home_does_not_answer() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.settings.profiles = vec![settings::Profile { name: "Work".into(), command: "htop".into() }];
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config"), "Host box\n").unwrap();
    assert_eq!(t.home.ssh_hosts(dir.path().into()), ["box"]);
    let _go = t.home.stop();
    let asked = std::time::Instant::now();
    assert!(t.home.ssh_hosts(dir.path().into()).is_empty());
    t.event(MAIN, key(u32::from(b' '), true, true), &mut ctx);
    assert!(asked.elapsed() < home::WAIT);
    let mut tree = Tree::window("Terminal", ctx.size);
    t.access(MAIN, &mut tree, &ctx);
    for row in ["sh", "Work"] {
        assert!(tree.find(Role::MenuItem, row).is_some(), "{row}");
    }
}

#[test]
fn closing_a_tab_mid_press_drops_the_press() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    let before = pids(&t);
    let (x, y) = centre(t.chrome_layout(&ctx).strip.tabs[2]);
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    t.event(MAIN, key(0x57, true, true), &mut ctx);
    assert_eq!(pids(&t), before[..2], "Ctrl+Shift+W closed the held tab");
    for x in [x - 2, x - 6, x - 200] {
        t.event(MAIN, Event::Pointer(PointerInput::Motion { x, y }), &mut ctx);
    }
    assert!(t.w.tabs.strip.dragging.is_none());
    assert_eq!(pids(&t), before[..2]);

    let (x, y) = centre(t.chrome_layout(&ctx).strip.closes[1]);
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    t.event(MAIN, key(0x57, true, true), &mut ctx);
    let release = PointerInput::Release {
        x: centre(t.chrome_layout(&ctx).strip.closes[0]).0,
        y,
        button: BTN_LEFT,
        mods: Mods::default(),
    };
    t.event(MAIN, Event::Pointer(release), &mut ctx);
    assert_eq!(pids(&t), before[..1], "the release closes nothing more");
}

#[test]
fn a_second_close_request_keeps_the_first_question() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&launch(&["/bin/sh", "-i"]), None).unwrap();
    t.w.tabs.list[1].write(b"sleep 30\n".as_slice().into());
    until("sleep holds the foreground", || t.w.tabs.list[1].busy());
    let pid = t.w.tabs.list[1].pid();
    t.event(MAIN, key(0x57, true, true), &mut ctx);
    assert_eq!(question(&t, MAIN).map(|(w, _)| w), Some(Asking::Tab(pid)));
    t.event(MAIN, Event::CloseRequest, &mut ctx);
    assert_eq!(question(&t, MAIN).map(|(w, _)| w), Some(Asking::Tab(pid)));
}

#[test]
fn ctrl_shift_comma_opens_options_and_ctrl_shift_space_the_new_tab_menu() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    assert!(t.event(MAIN, key(u32::from(b'<'), true, true), &mut ctx).redraw_all);
    assert_eq!(t.children(&ctx).first().map(|c| c.id), Some(OPTIONS));
    t.event(MAIN, key(u32::from(b' '), true, true), &mut ctx);
    assert!(t.w.chrome.menu.is_some());
    t.event(MAIN, key(keysym::RETURN, false, false), &mut ctx);
    assert!(t.w.chrome.menu.is_none());
    assert_eq!(t.w.tabs.list.len(), 2, "its first row is lit and Enter opens it");
    repriseapp::check_bar_room_for_tests(&mut t, OPTIONS, &mut ctx);
}

#[test]
fn a_toolbar_button_s_tip_names_its_key() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    let rested = |t: &mut Terminal, ctx: &mut Ctx, (x, y)| {
        let r = t.event(MAIN, Event::Pointer(PointerInput::Motion { x, y }), ctx);
        assert!(r.tick, "the tip waits for a rest");
        t.w.mouse.tips.age(std::time::Duration::from_millis(600));
        t.event(MAIN, Event::Tick, ctx);
        t.tip().map(|(text, _)| text)
    };
    let lay = t.chrome_layout(&ctx);
    let settings = centre(*lay.fit.rects.last().unwrap());
    assert_eq!(rested(&mut t, &mut ctx, settings).as_deref(), Some("Settings (Ctrl+Shift+,)"));
    let menu = centre(lay.strip.menu);
    assert_eq!(rested(&mut t, &mut ctx, menu).as_deref(), Some("New Tab Menu (Ctrl+Shift+Space)"));
}

#[test]
fn escape_and_ok_on_the_profile_box_give_terminal_options_the_keyboard_back() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.event(MAIN, key(u32::from(b'<'), true, true), &mut ctx);
    let add = |t: &mut Terminal| {
        let o = t.options.as_mut().unwrap();
        o.event(propsheet::Event::Page(2, form::Event::Pressed("add")));
        assert!(t.children(&test_ctx()).iter().any(|c| c.id == PROFILE));
    };
    let ids = |t: &Terminal| t.children(&test_ctx()).iter().map(|c| c.id).collect::<Vec<_>>();
    add(&mut t);
    assert_eq!(
        t.parent(PROFILE),
        Some(OPTIONS),
        "the box is owned by Options, which takes the keyboard back as it closes"
    );
    t.event(PROFILE, key(keysym::ESCAPE, false, false), &mut ctx);
    assert_eq!(ids(&t), [OPTIONS]);

    add(&mut t);
    let form = &mut t.options.as_mut().unwrap().editing.as_mut().unwrap().form;
    form.show_edit_text("name", "Top");
    form.show_edit_text("command", "htop");
    t.event(PROFILE, key(keysym::RETURN, false, false), &mut ctx);
    assert_eq!(ids(&t), [OPTIONS]);
    assert_eq!(t.options.as_ref().unwrap().settings().profiles.len(), 1);
}

#[test]
fn the_font_box_opens_over_options_and_its_pick_sets_the_cells_in_points() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.event(MAIN, key(u32::from(b'<'), true, true), &mut ctx);
    let o = t.options.as_mut().unwrap();
    o.event(propsheet::Event::Page(1, form::Event::Pressed("font")));
    assert!(t.children(&ctx).iter().any(|c| c.id == FONT));
    assert_eq!(t.parent(FONT), Some(OPTIONS));
    t.event(FONT, key(keysym::ESCAPE, false, false), &mut ctx);
    assert!(t.options.as_ref().unwrap().font_box.is_none());

    let o = t.options.as_mut().unwrap();
    o.event(propsheet::Event::Page(1, form::Event::Pressed("font")));
    let families = ["Test Mono".to_string()];
    o.font_box.as_mut().unwrap().form = fontdlg::size_form(&families, "Test Mono", 14);
    t.event(FONT, key(keysym::RETURN, false, false), &mut ctx);
    let s = t.options.as_ref().unwrap().settings();
    assert_eq!((s.font.as_str(), s.size), ("Test Mono", 14));
    apply(&mut t, |live| *live = s);
    assert_eq!(t.px, 19, "14 pt is 19 px");
}

#[test]
fn a_narrow_window_folds_the_toolbar_into_a_more_menu() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    let wide = t.chrome_layout(&ctx);
    assert_eq!(wide.fit.more, None, "800 px shows every button");
    let settings = *wide.fit.rects.last().unwrap();
    let lead = wide.fit.rects[0].x;
    assert_eq!(settings.right(), 800 - lead);

    let mut ctx = ctx.with_size((120, 300));
    let lay = t.chrome_layout(&ctx);
    let more = lay.fit.more.expect("120 px folds the strip");
    assert_eq!(more.right(), 120);
    assert!(lay.fit.rects.iter().all(|r| r.right() <= more.x));
    let folded: Vec<_> = lay.fit.folded(&t.w.chrome.bar).collect();
    assert_eq!(folded.last(), Some(&(t.w.chrome.bar.items.len() - 1)));

    t.event(MAIN, press(more.x + 4, more.y + 4, BTN_LEFT), &mut ctx);
    assert!(t.w.chrome.bar.more_held, "the » stays down while its menu is open");
    let rows = menu_rows(&mut t, &ctx);
    let rows: Vec<&str> = rows.iter().map(|r| r.0.as_str()).collect();
    let named = ["Copy", "Paste", "Find...", "Settings..."];
    assert_eq!(rows.len(), folded.len());
    assert_eq!(rows, named[named.len() - rows.len()..], "worded as the menus word them");
    t.event(MAIN, key(keysym::UP, false, false), &mut ctx);
    t.event(MAIN, key(keysym::RETURN, false, false), &mut ctx);
    assert!(t.w.chrome.menu.is_none());
    assert!(!t.w.chrome.bar.more_held);
    assert_eq!(t.children(&ctx).first().map(|c| c.id), Some(OPTIONS));
}

fn themed_ctx(theme: Theme) -> Ctx {
    Ctx::new(
        theme,
        TextRenderer::load(&FontConfig::default()).into(),
        reprisekit::icontheme::IconCache::new(reprisekit::icontheme::IconTheme::load("test", &[])),
        repriseapp::waker(),
    )
    .with_size((640, 400))
}

fn in_dir(dir: &std::path::Path, settings: Settings) -> Terminal {
    let mut t = Terminal::with_state(settings, None, dir.join("state.toml"), 100);
    t.config = dir.join("config.toml");
    t.loaded = home::mtime(&t.config);
    t
}

#[test]
fn see_through_solid_outside_glass() {
    let dir = tempfile::tempdir().unwrap();
    let t = in_dir(dir.path(), Settings { see_through: true, opacity: 50, ..Settings::default() });
    for i in [Interface::Classic, Interface::Blue] {
        let ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = in_dir(dir.path(), t.settings.clone());
        let mut c = Canvas::new(640, 400);
        t.draw(repriseapp::MAIN, &mut c, &ctx);
        assert_eq!(t.w.snap.alpha, 255, "{i:?} draws a solid background");
        assert_eq!(c.take_glass_top(), 0, "{i:?} shows no glass");
        let bar = t.chrome_layout(&ctx).toolbar;
        let pixel = c.get(bar.width / 2, bar.height / 2);
        assert_eq!(pixel >> 24, 0xFF, "{i:?} fills the toolbar between its buttons");
    }
    let ctx = themed_ctx(reprisekit::interfaces::theme_for(Interface::Glass));
    let mut t = in_dir(dir.path(), t.settings.clone());
    let mut c = Canvas::new(640, 400);
    t.draw(repriseapp::MAIN, &mut c, &ctx);
    assert_eq!(t.w.snap.alpha, 127, "50% opacity");
    assert_eq!(c.take_glass_top(), 400, "the whole client is glass");
    t.settings.see_through = false;
    t.draw(repriseapp::MAIN, &mut c, &ctx);
    assert_eq!(t.w.snap.alpha, 255);
    assert_eq!(c.take_glass_top(), chrome::band_height(&ctx.theme, false));
}

#[test]
fn a_font_landing_draws_the_whole_window_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings::default());
    let mut ctx = themed_ctx(Theme::default());
    let mut c = Canvas::new(640, 400);
    t.draw(repriseapp::MAIN, &mut c, &ctx);
    let whole = c.pixels.clone();
    let toolbar = t.chrome_layout(&ctx).toolbar;
    let (x, y) = (toolbar.width / 2, toolbar.height / 2);
    c.pixels.fill(0);
    t.draw(repriseapp::MAIN, &mut c, &ctx);
    assert_eq!(c.get(x, y), 0, "a draw with nothing changed keeps the chrome");
    repriseapp::Extended::fonts_landed(&mut t, &mut ctx);
    c.pixels.fill(0);
    t.draw(repriseapp::MAIN, &mut c, &ctx);
    assert!(c.pixels == whole);
}

#[test]
fn apply_updates_open_tabs() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings::default());
    let cmd = ["sh", "-c", "seq 1 200; sleep 600"].map(OsString::from);
    t.cmd = Some(cmd.to_vec());
    t.start(repriseapp::waker());
    t.spawn_tab(&launch(&["sh", "-c", "seq 1 200; sleep 600"]), None).unwrap();
    assert_eq!(t.w.tabs.list.len(), 2);
    until("the output reached every scrollback", || {
        t.w.tabs.list.iter().all(|tab| tab.history() >= 100)
    });

    apply(&mut t, |s| (s.scrollback, s.scheme) = (20, "light".into()));
    let ctx = themed_ctx(Theme::default());
    let scheme = t.scheme(&ctx.theme);
    for tab in &t.w.tabs.list {
        assert_eq!(tab.history(), 20, "every open tab keeps the new scrollback");
        let mut snap = Snapshot::new(0, 0, scheme.fg, scheme.bg);
        tab.snapshot(&scheme, None, &mut snap);
        assert_eq!(snap.bg, schemes::scheme("light", Interface::Classic).bg);
    }
    assert_eq!(settings::load(&dir.path().join("config.toml")).scrollback, 20);
}

#[test]
fn the_options_sheet_is_a_child_that_draws_under_every_interface() {
    let ctx = test_ctx();
    let dir = tempfile::tempdir().unwrap();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut t = in_dir(dir.path(), Settings::default());
        assert!(t.children(&ctx).is_empty());
        let ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        assert!(t.open_options().redraw_all);
        let ids: Vec<_> = t.children(&ctx).iter().map(|c| c.id).collect();
        assert_eq!(ids, [OPTIONS], "{i:?}");
        let (w, h) = t.children(&ctx)[0].size;
        let mut c = Canvas::new(w as u32, h as u32);
        t.draw(OPTIONS, &mut c, &ctx);
        let face = ctx.forms().colors.button_face;
        let face =
            (0xFF << 24) | u32::from(face.r) << 16 | u32::from(face.g) << 8 | u32::from(face.b);
        assert!(
            (0..h).any(|y| (0..w).any(|x| c.get(x, y) != face)),
            "{i:?}: the sheet draws something on the face"
        );
    }
}

#[test]
fn focus_reloads_changed_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings::default());
    t.cmd = Some(vec!["sleep".into(), "5".into()]);
    t.start(repriseapp::waker());
    let mut ctx = themed_ctx(Theme::default());
    let config = dir.path().join("config.toml");
    let write = |scrollback, secs| {
        let s = Settings { scrollback, scheme: "dark".into(), ..Settings::default() };
        settings::save(&config, &s).unwrap();
        let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
        std::fs::File::options().write(true).open(&config).unwrap().set_modified(at).unwrap();
    };
    write(300, 1_000_000);
    t.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(t.settings.scrollback, 300);
    assert_eq!(t.settings.scheme, "dark");
    write(400, 1_000_000);
    t.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(t.settings.scrollback, 300, "an unchanged mtime is not read");
    write(500, 2_000_000);
    t.event(repriseapp::MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(t.settings.scrollback, 500);
}

fn wake_until(t: &mut Terminal, what: &str, done: impl Fn(&Terminal) -> bool) {
    let mut ctx = themed_ctx(Theme::default());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !done(t) {
        assert!(std::time::Instant::now() < until, "{what}");
        t.event(MAIN, Event::Wake, &mut ctx);
        std::thread::yield_now();
    }
}

#[test]
fn a_start_on_a_home_that_does_not_answer_runs_on_the_defaults_until_the_file_lands() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("terminal.toml");
    let s = Settings { scrollback: 300, ..Settings::default() };
    settings::save(&config, &s).unwrap();
    let home = home::Home::new();
    let go = home.stop();
    let start = std::time::Instant::now();
    let cmd = Some(argv(&["sleep", "600"]));
    let state = dir.path().join("state.toml");
    let mut t = Terminal::open(home, config, state, cmd, None);
    t.start(repriseapp::waker());
    assert!(start.elapsed() < reprisebus::testbus::CEILING / 2, "the start waited on home");
    assert_eq!(t.settings, Settings::default());
    go.send(()).unwrap();
    wake_until(&mut t, "the settings never landed", |t| t.settings.scrollback == 300);
    t.kept.window = Some((500, 400));
    t.quit();
    assert!(
        !dir.path().join("state.toml").exists(),
        "a state file that did not answer at start is left as it was"
    );
}

#[test]
fn an_apply_before_the_start_read_lands_writes_only_its_fields_onto_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("terminal.toml");
    let kept = Settings { scheme: "light".into(), scrollback: 300, ..Settings::default() };
    settings::save(&config, &kept).unwrap();
    let home = home::Home::new();
    let go = home.stop();
    let state = dir.path().join("state.toml");
    let cmd = Some(argv(&["sleep", "600"]));
    let mut t = Terminal::open(home, config.clone(), state, cmd, None);
    t.start(repriseapp::waker());
    apply(&mut t, |s| s.size = 15);
    assert_eq!(t.settings.size, 15);
    assert_eq!(settings::load(&config), kept, "nothing is written before the read");
    go.send(()).unwrap();
    let want = Settings { size: 15, ..kept };
    wake_until(&mut t, "the settings never landed", |t| t.settings == want);
    assert_eq!(settings::load(&config), want);
}

#[test]
fn a_settings_read_that_lands_after_an_apply_leaves_the_applied_settings() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings::default());
    let config = dir.path().join("config.toml");
    let s = Settings { scrollback: 300, ..Settings::default() };
    settings::save(&config, &s).unwrap();
    let go = t.home.stop();
    assert!(!t.reload(), "nothing is taken before the read lands");
    let applied = Settings { scrollback: 20, ..Settings::default() };
    apply(&mut t, |s| *s = applied.clone());
    go.send(()).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while settings::load(&config) != applied {
        assert!(std::time::Instant::now() < until, "the write never landed");
        std::thread::yield_now();
    }
    let mut ctx = themed_ctx(Theme::default());
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(t.settings, applied);
}

#[test]
fn a_close_while_home_holds_a_write_hides_the_windows_and_quits_once_it_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings::default());
    t.cmd = Some(argv(&["sleep", "600"]));
    t.start(repriseapp::waker());
    t.w.tabs.list[0].stand_in_for_shell();
    let mut ctx = themed_ctx(Theme::default());
    ctx.size = (900, 500);
    t.event(MAIN, Event::Resized, &mut ctx);
    let go = t.home.stop();
    let applied = Settings { scrollback: 20, ..Settings::default() };
    apply(&mut t, |s| *s = applied.clone());
    t.open_options();
    let reply = t.event(MAIN, Event::CloseRequest, &mut ctx);
    assert!(!reply.quit, "the settings are still out");
    assert!(t.children(&ctx).is_empty());
    assert!(repriseapp::Extended::hidden(&t));
    assert!(t.w.tabs.list.is_empty(), "the tabs' programs are hung up on");
    let config = dir.path().join("config.toml");
    go.send(()).unwrap();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !t.event(MAIN, Event::Wake, &mut ctx).quit {
        assert!(std::time::Instant::now() < until, "it never quit");
        std::thread::yield_now();
    }
    assert_eq!(settings::load(&config), applied);
    let next = in_dir(dir.path(), Settings::default());
    assert_eq!(next.initial_size(&ctx), (900, 500));
}

#[test]
fn a_window_closed_before_its_settings_fail_to_save_comes_back_to_say_so() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings::default());
    t.cmd = Some(argv(&["sleep", "600"]));
    t.start(repriseapp::waker());
    t.w.tabs.list[0].stand_in_for_shell();
    std::fs::create_dir(&t.config).unwrap();
    let go = t.home.stop();
    apply(&mut t, |s| s.scrollback = 20);
    assert!(!t.event(MAIN, Event::CloseRequest, &mut ctx).quit);
    assert!(repriseapp::Extended::hidden(&t));
    go.send(()).unwrap();
    wake_until(&mut t, "it never said so", |t| question(t, MAIN).is_some());
    assert!(!repriseapp::Extended::hidden(&t));
    let win = box_win(&t);
    assert!(t.children(&ctx).iter().any(|c| c.id == win));
    let reply = t.event(win, key(keysym::RETURN, false, false), &mut ctx);
    assert!(quits(&mut t, reply));
}

#[test]
fn apply_draws_every_row_again() {
    let ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    let (w, h) = ctx.size;
    let mut c = Canvas::new(w as u32, h as u32);
    t.draw(MAIN, &mut c, &ctx);
    c.take_damage();
    t.draw(MAIN, &mut c, &ctx);
    assert!(c.take_damage().is_some(), "an unchanged frame reports its rects");
    t.take(Settings { scheme: "light".into(), ..t.settings.clone() });
    t.draw(MAIN, &mut c, &ctx);
    assert_eq!(c.take_damage(), None, "the whole canvas changed");
    let bg = schemes::scheme("light", Interface::Classic).bg;
    let px = c.get(w / 2, h - 5);
    assert_eq!(px & 0xFFFFFF, u32::from(bg.r) << 16 | u32::from(bg.g) << 8 | u32::from(bg.b));
}

#[test]
fn leaving_glass_draws_a_see_through_grid_solid() {
    let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(Interface::Glass));
    let mut t = terminal(&["cat"]);
    t.settings.see_through = true;
    let (w, h) = ctx.size;
    let mut c = Canvas::new(w as u32, h as u32);
    t.draw(MAIN, &mut c, &ctx);
    assert!(c.get(w / 2, h - 5) >> 24 < 255, "see-through under Glass");
    ctx.theme = Theme::default();
    t.draw(MAIN, &mut c, &ctx);
    for y in (chrome::band_height(&ctx.theme, false)..h).step_by(7) {
        assert_eq!(c.get(w / 2, y) >> 24, 255, "row at {y} is solid");
    }
}

/// A logical point in grid cell (`col`, `row`) at scale 1, in its left half or its right.
fn cell_point(t: &mut Terminal, ctx: &Ctx, col: i32, row: i32, right: bool) -> (i32, i32) {
    let m = t.metrics(1);
    let g = chrome::grid_rect(ctx, false);
    let x = if right { m.cell_w * 3 / 4 } else { m.cell_w / 4 };
    (g.x + col * m.cell_w + x, g.y + row * m.cell_h + m.cell_h / 2)
}

fn row_text(t: &Terminal, row: usize) -> String {
    let mut snap = Snapshot::new(0, 0, Color::rgb(0, 0, 0), Color::rgb(0, 0, 0));
    let scheme = schemes::scheme("reprise", Interface::Classic);
    t.w.tabs.current().unwrap().snapshot(&scheme, None, &mut snap);
    snap.row_text(row)
}

fn pointer(t: &mut Terminal, ctx: &mut Ctx, p: PointerInput) -> Reply {
    t.event(MAIN, Event::Pointer(p), ctx)
}

fn drag(t: &mut Terminal, ctx: &mut Ctx, from: (i32, i32), to: (i32, i32), mods: Mods) -> Reply {
    let (x, y) = cell_point(t, ctx, from.0, from.1, false);
    let press = PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods };
    pointer(t, ctx, press);
    let (x, y) = cell_point(t, ctx, to.0, to.1, true);
    pointer(t, ctx, PointerInput::Motion { x, y });
    let release = PointerInput::Release { x, y, button: BTN_LEFT, mods };
    pointer(t, ctx, release)
}

#[test]
fn a_selection_copies_to_primary_and_shift_overrides_mouse_mode() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", "printf 'abc def'; sleep 600"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the text shows", || row_text(&t, 0) == "abc def");
    let reply = drag(&mut t, &mut ctx, (1, 0), (5, 0), Mods::default());
    assert_eq!(reply.copy_primary.as_deref(), Some("bc de"));
    assert!(!reply.paste_primary);

    let mut t = terminal(&["sh", "-c", "printf '\\033[?1000h\\033[?1006habc def'; sleep 600"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the program takes the mouse", || {
        t.w.tabs.current().unwrap().mode().contains(TermMode::SGR_MOUSE)
            && row_text(&t, 0) == "abc def"
    });
    let reply = drag(&mut t, &mut ctx, (1, 0), (5, 0), Mods::default());
    assert_eq!(reply.copy_primary, None, "the press went to the program");
    assert_eq!(t.w.tabs.current().unwrap().selection(), None);
    let shift = Mods::SHIFT;
    let reply = drag(&mut t, &mut ctx, (1, 0), (5, 0), shift);
    assert_eq!(reply.copy_primary.as_deref(), Some("bc de"));
}

#[test]
fn a_drag_past_the_grid_scrolls_under_the_selection_and_shift_click_extends_it() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", "seq -f 'row %03g' 200; exec sleep 600"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    let ((_, rows), _) = t.w.fitted.unwrap();
    until("the last row shows", || (0..rows).any(|r| row_text(&t, r) == "row 200"));
    let grid = chrome::grid_rect(&ctx, false);
    let from = cell_point(&mut t, &ctx, 0, 0, false);
    let held = |t: &mut Terminal, ctx: &mut Ctx, to: i32| {
        let (x, y) = from;
        let mods = Mods::default();
        pointer(t, ctx, PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods });
        assert!(!pointer(t, ctx, PointerInput::Motion { x, y: y + 1 }).tick, "in the grid");
        assert!(pointer(t, ctx, PointerInput::Motion { x, y: to }).tick, "past the grid");
        let ticks = (1..500).find(|_| !t.event(MAIN, Event::Tick, ctx).tick).expect("an end");
        let release = PointerInput::Release { x, y: to, button: BTN_LEFT, mods };
        (ticks, pointer(t, ctx, release).copy_primary.unwrap_or_default())
    };
    let above = row_text(&t, 0);
    let (slow, picked) = held(&mut t, &mut ctx, grid.y - 1);
    assert!(picked.starts_with("row 001\n"), "up to the first row, from {above}: {picked}");
    assert_eq!(row_text(&t, 0), "row 001");
    let (fast, picked) = held(&mut t, &mut ctx, grid.bottom() + 200);
    assert!(picked.starts_with("row 001\n") && picked.contains("row 200"), "{picked}");
    assert!(fast < slow, "farther out is faster: {fast} and {slow} ticks");

    let click = |t: &mut Terminal, ctx: &mut Ctx, (x, y), mods| {
        pointer(t, ctx, PointerInput::Press { x, y, button: BTN_LEFT, time: 9000, mods });
        pointer(t, ctx, PointerInput::Release { x, y, button: BTN_LEFT, mods }).copy_primary
    };
    assert_eq!(click(&mut t, &mut ctx, from, Mods::default()), None);
    t.w.tabs.current().unwrap().scroll(Scroll::Top);
    let picked = click(&mut t, &mut ctx, from, Mods::SHIFT).unwrap_or_default();
    assert!(picked.starts_with("row 001\n"), "{picked}");
    let clicked: usize = above["row ".len()..].parse().unwrap();
    assert_eq!(picked.lines().count(), clicked - 1, "up to the row of the first click: {picked}");
}

#[test]
fn middle_click_pastes_the_primary_selection() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    let (x, y) = cell_point(&mut t, &ctx, 2, 2, false);
    assert!(t.event(MAIN, press(x, y, 0x112), &mut ctx).paste_primary);
    t.event(MAIN, Event::PastedPrimary("from primary".into()), &mut ctx);
    until("cat echoes it", || row_text(&t, 0) == "from primary");
}

#[test]
fn the_wheel_and_shift_home_and_end_move_the_scrollback() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", "seq 100; sleep 600"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the lines scroll off", || {
        t.w.tabs.current().unwrap().with_term(|term| {
            use alacritty_terminal::grid::Dimensions;
            term.history_size() > 10
        })
    });
    let (x, y) = cell_point(&mut t, &ctx, 0, 0, false);
    pointer(&mut t, &mut ctx, PointerInput::Scroll { x, y, rows: -3 });
    let offset =
        |t: &Terminal| t.w.tabs.current().unwrap().with_term(|term| term.grid().display_offset());
    assert_eq!(offset(&t), 3);
    pointer(&mut t, &mut ctx, PointerInput::Scroll { x, y, rows: 3 });
    assert_eq!(offset(&t), 0);
    t.event(MAIN, key(0xff50, false, true), &mut ctx);
    assert_eq!(row_text(&t, 0), "1", "Shift+Home");
    t.event(MAIN, key(0xff57, false, true), &mut ctx);
    assert_eq!(offset(&t), 0, "Shift+End");
    let px = t.px;
    ctx.ctrl_held = true;
    for (rows, size) in [(-3, px + 1), (-1, px + 1), (6, px - 1)] {
        pointer(&mut t, &mut ctx, PointerInput::Scroll { x, y, rows });
        assert_eq!((t.px, offset(&t)), (size, 0), "{rows} rows with Ctrl");
    }
}

/// Draws over `c`'s last frame and compares it, and what its damage put on `screen`, with a frame
/// drawn whole. The rects damaged.
fn redraw(t: &mut Terminal, c: &mut Canvas, screen: &mut Canvas, ctx: &Ctx, what: &str) -> usize {
    t.draw(MAIN, c, ctx);
    let damage = c.take_damage().unwrap_or_else(|| vec![c.bounds()]);
    for r in &damage {
        screen.with_clip(*r, |s| s.copy_from(c));
    }
    let mut whole = Canvas::with_scale(c.width, c.height, c.scale());
    whole.set_preedit(c.preedit().cloned());
    t.draw(MAIN, &mut whole, ctx);
    for (shows, of) in [(&*c, "the window"), (&*screen, "the damage")] {
        let same = shows.pixels == whole.pixels;
        assert!(same, "{what}: {of} differs in {:?}", shows.differing_rect(&whole));
    }
    damage.len()
}

#[test]
fn a_scroll_moves_the_rows_it_keeps_and_draws_the_rest_as_a_whole_frame_does() {
    let family = "\u{1f469}\u{200d}\u{1f469}\u{200d}\u{1f467}".repeat(100);
    let script = format!(
        "stty -echo; i=0; while [ $i -lt 90 ]; do \
         printf '%s \\033[4%dmgj\\033[0m\\n' $i $((i % 8)); \
         [ $((i % 9)) = 0 ] && echo 'g {family}'; i=$((i + 1)); done; \
         while read x; do case $x in \
         place) printf '\\033[13;3H';; \
         lift) printf '\\0337\\033[999H\\n\\0338';; \
         *) echo \"$x came\";; esac; done"
    );
    for (look, scale) in [(Interface::Classic, 1), (Interface::Blue, 2), (Interface::Glass, 1)] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(look));
        let mut t = terminal(&["sh", "-c", &script]);
        t.follow_scale(MAIN, scale, &mut ctx);
        let last = t.w.tabs.current().unwrap().size().1 - 2;
        until("the lines show", || row_text(&t, last).starts_with("89 "));
        let mut c = Canvas::with_scale(640, 400, scale);
        let mut screen = c.clone();
        t.draw(MAIN, &mut screen, &ctx);
        let (x, y) = cell_point(&mut t, &ctx, 2, 2, false);
        redraw(&mut t, &mut c, &mut screen, &ctx, "the first frame");
        let wheel = |rows| Event::Pointer(PointerInput::Scroll { x, y, rows });
        for (i, rows) in
            [-1, -1, -3, 2, -4, -6, -1, -1, -1, 1, 1, 1, 1, 1, 1, 1, 60].into_iter().enumerate()
        {
            if i == 4 {
                drag(&mut t, &mut ctx, (1, 3), (4, 5), Mods::default());
            }
            t.event(MAIN, wheel(rows), &mut ctx);
            let what = format!("{look:?}@{scale}, turn {i} by {rows}");
            let rects = redraw(&mut t, &mut c, &mut screen, &ctx, &what);
            assert!(rects < last, "{what}: {rects} rects");
        }
        let tell = |t: &Terminal, what: &str| {
            t.w.tabs.current().unwrap().write(format!("{what}\n").into_bytes().into());
        };
        c.set_preedit(reprisekit::textedit::Preedit::new("gj".into(), 2, 2));
        let (x, y) = centre(t.chrome_layout(&ctx).fit.rects[0]);
        for what in ["with a preedit", "after it", "under a tip", "under a tip again"] {
            tell(&t, what);
            until("a line comes", || row_text(&t, last) == format!("{what} came"));
            t.event(MAIN, Event::Wake, &mut ctx);
            redraw(&mut t, &mut c, &mut screen, &ctx, &format!("{look:?}@{scale}, {what}"));
            c.set_preedit(None);
            if what == "after it" {
                pointer(&mut t, &mut ctx, PointerInput::Motion { x, y });
                t.w.mouse.tips.age(std::time::Duration::from_millis(600));
                t.event(MAIN, Event::Tick, &mut ctx);
                assert!(t.tip().is_some());
            }
        }
        pointer(&mut t, &mut ctx, PointerInput::Leave);
        // The cursor keeps its row while the lines around it scroll.
        let at = |t: &Terminal| {
            let row = |t: &mut alacritty_terminal::term::Term<_>| t.grid().cursor.point.line.0;
            let tab = t.w.tabs.current().unwrap();
            (tab.with_term(row), tab.scrollback().history)
        };
        let (_, history) = at(&t);
        for (what, to) in [("place", (12, history)), ("lift", (12, history + 1))] {
            tell(&t, what);
            until("the cursor stands there", || at(&t) == to);
            redraw(&mut t, &mut c, &mut screen, &ctx, &format!("{look:?}@{scale}, {what}"));
        }
    }
}

#[test]
fn the_grid_leaves_the_scrollback_bar_its_columns() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    let (grid, bar) = (chrome::grid_rect(&ctx, false), chrome::bar_rect(&ctx, false));
    let w = ctx.theme.controls().scroll;
    assert_eq!((bar.x, bar.right()), (800 - w, 800));
    assert_eq!(grid.right(), bar.x);
    assert_eq!(
        (bar.y, bar.bottom()),
        (chrome::band_height(&ctx.theme, false), 600),
        "the bar runs from the chrome to the bottom"
    );
    let m = termgrid::metrics(&t.font, t.px, 1);
    assert_eq!(t.w.tabs.list[0].size().0, ((800 - w) / m.cell_w) as usize);
    let mut c = Canvas::new(800, 600);
    t.draw(MAIN, &mut c, &ctx);
    let face = ctx.theme.colors.button_face.argb();
    let (x, y) = centre(bar);
    assert_eq!(c.pixels[(y * 800 + x) as usize], face, "the up arrow's face");
}

/// A terminal at scale 1 that printed 100 lines, most of them scrolled off.
fn scrolled_off(ctx: &mut Ctx) -> Terminal {
    let mut t = terminal(&["sh", "-c", "seq 100; sleep 600"]);
    t.follow_scale(MAIN, 1, ctx);
    until("the lines scroll off", || {
        let sb = t.w.tabs.current().unwrap().scrollback();
        sb.history + sb.rows > 100
    });
    t
}

#[test]
fn the_bars_track_pages_its_arrow_steps_and_its_thumb_drags_through_the_scrollback() {
    let mut ctx = test_ctx();
    let mut t = scrolled_off(&mut ctx);
    let at = |t: &Terminal| t.w.tabs.current().unwrap().scrollback();
    let bar = chrome::bar_rect(&ctx, false);
    let thumb_min = ctx.theme.controls().thumb_min;
    let thumb = |t: &Terminal| at(t).at().parts(bar, thumb_min).thumb.unwrap();
    let (x, sb) = (bar.x + bar.width / 2, at(&t));
    assert_eq!(sb.offset, 0);
    assert_eq!(thumb(&t).bottom(), bar.bottom() - bar.width, "at the newest rows");

    let above = thumb(&t).y - 2;
    t.event(MAIN, press(x, above, BTN_LEFT), &mut ctx);
    t.event(MAIN, release(x, above), &mut ctx);
    assert_eq!(at(&t).offset, sb.rows);

    let reply = t.event(MAIN, press(x, bar.y + 2, BTN_LEFT), &mut ctx);
    assert!(reply.tick, "a held arrow asks for ticks to repeat on");
    assert_eq!(at(&t).offset, sb.rows + 1);
    t.event(MAIN, release(x, bar.y + 2), &mut ctx);
    assert!(!t.w.bar.holding());

    let grab = thumb(&t).y + 2;
    t.event(MAIN, press(x, grab, BTN_LEFT), &mut ctx);
    let far = PointerInput::Motion { x: x - 300, y: -500 };
    assert!(pointer(&mut t, &mut ctx, far).redraw);
    assert_eq!(at(&t).offset, sb.history, "dragged off the bar past its top: the oldest rows");
    t.event(MAIN, release(x - 300, -500), &mut ctx);
    pointer(&mut t, &mut ctx, PointerInput::Motion { x, y: 590 });
    assert_eq!(at(&t).offset, sb.history);

    let wheel = PointerInput::Scroll { x, y: bar.y + 40, rows: 3 };
    pointer(&mut t, &mut ctx, wheel);
    assert_eq!(at(&t).offset, sb.history - 3, "the wheel over the bar");
    t.event(MAIN, key(keysym::DOWN, false, false), &mut ctx);
    assert_eq!(at(&t).offset, 0, "a key goes back to the newest rows");
}

#[test]
fn a_toolbar_press_survives_a_closed_tab() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    t.follow_scale(MAIN, 1, &mut ctx);
    let (x, y) = centre(*t.chrome_layout(&ctx).fit.rects.last().unwrap());
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    t.event(MAIN, key(0x57, true, true), &mut ctx);
    assert_eq!(t.w.tabs.list.len(), 1, "Ctrl+Shift+W closed a tab");
    assert_eq!(t.w.chrome.bar.pressed, Some(t.w.chrome.bar.items.len() - 1));
    let release = PointerInput::Release { x, y, button: BTN_LEFT, mods: Mods::default() };
    t.event(MAIN, Event::Pointer(release), &mut ctx);
    assert_eq!(t.w.chrome.bar.pressed, None);
    assert_eq!(t.children(&ctx).first().map(|c| c.id), Some(OPTIONS));
}

/// A 1 MB paste into a program reading raw bytes reaches the PTY as one write and arrives whole.
fn paste_arrives(bracketed: bool) {
    const MB: usize = 1 << 20;
    let marks = if bracketed { 12 } else { 0 };
    let script = format!(
        "{} stty raw -echo; echo ready; head -c {} | wc -c; sleep 600",
        if bracketed { "printf '\\033[?2004h';" } else { "" },
        MB + marks
    );
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", &script]);
    t.settings.confirm_multiline_paste = false;
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the program reads raw", || row_text(&t, 0) == "ready");
    let mode = t.w.tabs.current().unwrap().mode();
    assert_eq!(mode.contains(TermMode::BRACKETED_PASTE), bracketed);
    let text = format!("{}\n", "a".repeat(1023)).repeat(1024);
    assert_eq!(text.len(), MB);
    t.w.tabs.current().unwrap().written.borrow_mut().clear();
    let start = reprisebus::testbus::thread_cpu_time();
    t.event(MAIN, Event::Pasted(text.into()), &mut ctx);
    // Only an O(n^2) pass gets near this; a linear one takes a few ms even unoptimised.
    let took = reprisebus::testbus::thread_cpu_time() - start;
    assert!(took < std::time::Duration::from_millis(250), "the paste took {took:?} of CPU");
    let lens: Vec<usize> =
        t.w.tabs.current().unwrap().written.borrow().iter().map(Vec::len).collect();
    assert_eq!(lens, [MB + marks], "one write of the whole paste");
    let count = (MB + marks).to_string();
    until("every byte arrives", || (0..4).any(|r| row_text(&t, r).trim() == count));
}

#[test]
fn a_multi_line_paste_asks_first() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    let written = |t: &Terminal| t.w.tabs.list[0].written.borrow().concat();
    t.event(MAIN, Event::Pasted("one line".into()), &mut ctx);
    assert_eq!(written(&t), b"one line");
    t.w.tabs.list[0].written.borrow_mut().clear();

    t.event(MAIN, Event::Pasted("echo a\necho b\n".into()), &mut ctx);
    assert!(written(&t).is_empty());
    let Some((b, Asking::Paste { .. })) = t.asks(MAIN).and_then(|a| a.up()) else {
        panic!("the paste asks");
    };
    assert!(b.fields.text.contains("echo a\necho b"), "{}", b.fields.text);
    settle(&mut t, MAIN);
    t.event(box_win(&t), key(keysym::ESCAPE, false, false), &mut ctx);
    assert!(question(&t, MAIN).is_none());
    assert!(written(&t).is_empty());

    t.event(MAIN, Event::Pasted("echo a\necho b\n".into()), &mut ctx);
    t.event(box_win(&t), key(keysym::RETURN, false, false), &mut ctx);
    assert!(
        question(&t, MAIN).is_some() && written(&t).is_empty(),
        "an Enter right after the paste answers nothing"
    );
    let Event::Key(enter) = key(keysym::RETURN, false, false) else { unreachable!() };
    t.event(box_win(&t), Event::KeyUp(enter), &mut ctx);
    settle(&mut t, MAIN);
    t.event(box_win(&t), key(keysym::RETURN, false, false), &mut ctx);
    assert_eq!(written(&t), b"echo a\recho b\r");
    t.w.tabs.list[0].written.borrow_mut().clear();

    t.settings.confirm_multiline_paste = false;
    t.event(MAIN, Event::Pasted("x\ny".into()), &mut ctx);
    assert!(question(&t, MAIN).is_none());
    assert_eq!(written(&t), b"x\ry");
}

#[test]
fn a_paste_question_shows_the_first_lines() {
    let text = format!("{}\n", "x".repeat(70)).repeat(8);
    let q = paste_question(&text);
    let shown: Vec<&str> = q.lines().filter(|l| l.starts_with('x')).collect();
    assert_eq!(shown.len(), PASTE_SHOWN.0);
    assert_eq!(shown[0], format!("{}...", "x".repeat(PASTE_SHOWN.1)));
    assert!(q.contains("\n...\n"), "more lines than shown end in an ellipsis");
}

#[test]
fn big_paste_chunks() {
    paste_arrives(false);
    paste_arrives(true);
}

#[test]
fn find_opens_beside_the_window_and_closes_with_it() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.event(MAIN, key(0x46, true, true), &mut ctx);
    assert!(t.children(&ctx).iter().any(|c| c.id == FIND && !c.modal));
    t.event(FIND, Event::CloseRequest, &mut ctx);
    assert!(t.children(&ctx).iter().all(|c| c.id != FIND));
}

#[test]
fn a_miss_says_so() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.event(MAIN, key(0x46, true, true), &mut ctx);
    t.event(FIND, key(0xff0d, false, false), &mut ctx);
    assert_eq!(question(&t, MAIN), None, "nothing to look for");
    t.event(FIND, Event::CloseRequest, &mut ctx);
    t.last_find.text = "zzqq-not-there".into();
    t.event(MAIN, key(0x46, true, true), &mut ctx);
    t.event(FIND, key(0xff0d, false, false), &mut ctx);
    assert_eq!(t.last_find.text, "zzqq-not-there", "Find Next searched for the seeded query");
    assert_eq!(question(&t, MAIN).map(|(w, _)| w), Some(Asking::NotFound));
    let notfound = box_win(&t);
    assert_eq!(t.parent(notfound), Some(FIND), "the keyboard goes back to Find");
    assert!(t.children(&ctx).iter().any(|c| c.id == notfound));
    t.event(notfound, key(0xff0d, false, false), &mut ctx);
    assert!(t.children(&ctx).iter().all(|c| c.id != notfound));
}

#[test]
fn switching_tabs_moves_the_search() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    t.w.tabs.strip.open = 0;
    t.w.tabs.current().unwrap().find("x", false, true);
    assert!(t.w.tabs.list[0].searching());
    t.event(MAIN, key(0xff09, true, false), &mut ctx);
    assert_eq!(t.w.tabs.strip.open, 1);
    assert!(!t.w.tabs.list[0].searching(), "the old tab stops highlighting");
}

#[test]
fn a_held_selection_ends_with_its_tab() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", "printf 'abc def'; sleep 600"]);
    t.spawn_tab(&launch(&["sh", "-c", "printf 'uvw xyz'; sleep 600"]), None).unwrap();
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the text shows", || row_text(&t, 0) == "uvw xyz");
    // Presses far apart in time, so none pairs into a double click.
    let clock = std::cell::Cell::new(0);
    let left = |t: &mut Terminal, ctx: &mut Ctx, col: i32, press: bool| {
        let (x, y) = cell_point(t, ctx, col, 0, !press);
        if !press {
            pointer(t, ctx, PointerInput::Motion { x, y });
        }
        let p = match press {
            true => PointerInput::Press {
                x,
                y,
                button: BTN_LEFT,
                time: clock.replace(clock.get() + 10_000),
                mods: Mods::default(),
            },
            false => PointerInput::Release { x, y, button: BTN_LEFT, mods: Mods::default() },
        };
        pointer(t, ctx, p)
    };

    let tab = key(0xff09, true, false);
    t.event(MAIN, tab.clone(), &mut ctx);
    left(&mut t, &mut ctx, 1, true);
    left(&mut t, &mut ctx, 2, false);
    t.event(MAIN, tab.clone(), &mut ctx);
    left(&mut t, &mut ctx, 1, true);
    t.event(MAIN, tab, &mut ctx);
    assert_eq!(t.w.tabs.strip.open, 0, "Ctrl+Tab switched tabs mid-drag");
    let reply = left(&mut t, &mut ctx, 5, false);
    assert_eq!(reply.copy_primary, None, "the switch ended the drag");
    assert_eq!(t.w.tabs.current().unwrap().selection().as_deref(), Some("bc"));

    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    t.w.tabs.select(0);
    left(&mut t, &mut ctx, 1, true);
    let (x, y) = centre(t.chrome_layout(&ctx).strip.tabs[2]);
    t.event(MAIN, press(x, y, 0x112), &mut ctx);
    assert_eq!(t.w.tabs.list.len(), 2, "middle-click closed another tab");
    let reply = left(&mut t, &mut ctx, 5, false);
    assert_eq!(reply.copy_primary.as_deref(), Some("bc de"));

    left(&mut t, &mut ctx, 1, true);
    t.event(MAIN, key(0x57, true, true), &mut ctx);
    assert_eq!(t.w.tabs.list.len(), 1, "Ctrl+Shift+W closed the held tab");
    let reply = left(&mut t, &mut ctx, 5, false);
    assert_eq!(reply.copy_primary, None, "closing the open tab ended the drag");
}

#[test]
fn every_reported_press_reports_its_release() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", "printf '\\033[?1000h\\033[?1006h'; sleep 600"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the program takes the mouse", || {
        t.w.tabs.current().unwrap().mode().contains(TermMode::SGR_MOUSE)
    });
    let (x, y) = cell_point(&mut t, &ctx, 0, 0, false);
    let px = t.px;
    ctx.ctrl_held = true;
    pointer(&mut t, &mut ctx, PointerInput::Scroll { x, y, rows: -3 });
    ctx.ctrl_held = false;
    assert_eq!(t.px, px, "Ctrl with the wheel goes to the program too");
    let release =
        |button| Event::Pointer(PointerInput::Release { x, y, button, mods: Mods::default() });
    t.w.tabs.current().unwrap().written.borrow_mut().clear();
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    t.event(MAIN, press(x, y, repriseapp::BTN_RIGHT), &mut ctx);
    t.event(MAIN, release(repriseapp::BTN_RIGHT), &mut ctx);
    t.event(MAIN, release(BTN_LEFT), &mut ctx);
    let written = t.w.tabs.current().unwrap().written.borrow().concat();
    assert_eq!(
        String::from_utf8(written).unwrap(),
        "\x1b[<0;1;1M\x1b[<2;1;1M\x1b[<2;1;1m\x1b[<0;1;1m"
    );
}

#[test]
fn a_covered_window_reports_the_held_button_released_and_offers_the_ended_sweep() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", "printf '\\033[?1002h\\033[?1006h'; sleep 600"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the program takes the mouse", || {
        t.w.tabs.current().unwrap().mode().contains(TermMode::SGR_MOUSE)
    });
    let motion = |t: &mut Terminal, ctx: &mut Ctx, col| {
        let (x, y) = cell_point(t, ctx, col, 0, false);
        pointer(t, ctx, PointerInput::Motion { x, y })
    };
    let (x, y) = cell_point(&mut t, &ctx, 0, 0, false);
    t.w.tabs.current().unwrap().written.borrow_mut().clear();
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    motion(&mut t, &mut ctx, 2);
    repriseapp::cover(&mut t, MAIN, &ctx);
    motion(&mut t, &mut ctx, 4);
    let written = t.w.tabs.current().unwrap().written.borrow().concat();
    assert_eq!(String::from_utf8(written).unwrap(), "\x1b[<0;1;1M\x1b[<32;3;1M\x1b[<0;3;1m");

    let mut t = terminal(&["sh", "-c", "printf 'abc def'; sleep 600"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the text shows", || row_text(&t, 0) == "abc def");
    let (x, y) = cell_point(&mut t, &ctx, 1, 0, false);
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    motion(&mut t, &mut ctx, 3);
    let swept = t.w.tabs.current().unwrap().selection();
    repriseapp::cover(&mut t, MAIN, &ctx);
    let reply = motion(&mut t, &mut ctx, 6);
    assert_eq!(t.w.tabs.current().unwrap().selection(), swept);
    assert_eq!(reply.copy_primary, swept);
    assert!(swept.is_some_and(|s| !s.is_empty()));
    let reply = motion(&mut t, &mut ctx, 5);
    assert_eq!(reply.copy_primary, None);
}

#[test]
fn a_file_with_a_wrong_value_is_named_at_the_start_and_kept_by_the_next_change() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().unwrap();
    let config = dir.path().join("terminal.toml");
    let text = "size = 10.5\n[[profiles]]\nname = \"Top\"\ncommand = \"htop\"\n";
    std::fs::write(&config, text).unwrap();
    let cmd = Some(argv(&["cat"]));
    let state = dir.path().join("state.toml");
    let mut t = Terminal::open(home::Home::new(), config.clone(), state, cmd, None);
    t.start(repriseapp::waker());
    t.event(MAIN, Event::Focus(true), &mut ctx);
    let said = box_text(&t);
    assert!(said.starts_with("The value of size in /") && said.contains("terminal.toml"), "{said}");
    t.event(box_win(&t), key(keysym::RETURN, false, false), &mut ctx);
    apply(&mut t, |s| s.scrollback = 300);
    let bad = dir.path().join("terminal.toml.bad");
    assert_eq!(std::fs::read_to_string(&bad).unwrap(), text);
    let kept = settings::load(&config);
    assert_eq!((kept.scrollback, kept.profiles.len()), (300, 1));

    let said = |t: &Terminal| question(t, MAIN).is_some();
    type Row = (bool, &'static str, fn(&mut Settings));
    let rows: [Row; 2] = [
        (false, "size = [", |s| s.blink = false),
        (true, "scheme = \"light\"\n", |s| s.opacity = 50),
    ];
    for (late, text, edit) in rows {
        std::fs::write(&config, text).unwrap();
        mode(dir.path(), 0o500);
        let held = late.then(|| t.home.stop());
        apply(&mut t, edit);
        t.event(MAIN, Event::Wake, &mut ctx);
        assert_eq!(said(&t), !late);
        drop(held);
        if late {
            t.open_options();
        }
        wake_until(&mut t, "a failed write is never told", said);
        assert!(box_text(&t).starts_with("Terminal cannot save the settings in /"));
        let over = if late { OPTIONS } else { MAIN };
        assert_eq!(t.parent(box_win(&t)), Some(over));
        t.event(box_win(&t), key(keysym::RETURN, false, false), &mut ctx);
        mode(dir.path(), 0o700);
        let left = std::fs::read_to_string(&config).unwrap();
        assert_eq!(left, text, "nothing is written without a copy");
    }

    let mut want =
        Settings { scheme: "light".into(), blink: false, opacity: 50, ..Settings::default() };
    t.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(t.settings, want, "what was not written stays in force");
    apply(&mut t, |s| s.scrollback = 301);
    want.scrollback = 301;
    assert_eq!(settings::load(&config), want, "and is written later");
}

#[test]
fn a_change_that_was_not_written_gives_way_to_what_came_after_it() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings::default());
    t.cmd = Some(argv(&["cat"]));
    t.start(repriseapp::waker());
    let config = t.config.clone();
    settings::save(&config, &Settings::default()).unwrap();

    let first = t.home.stop();
    apply(&mut t, |s| s.opacity = 50);
    let second = t.home.stop();
    apply(&mut t, |s| s.opacity = 80);
    mode(dir.path(), 0o500);
    drop(first);
    wake_until(&mut t, "the first write never failed", |t| question(t, MAIN).is_some());
    mode(dir.path(), 0o700);
    drop(second);
    until("the second write lands", || t.home.idle());
    t.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(t.settings.opacity, 80, "the later change stands");

    mode(dir.path(), 0o500);
    apply(&mut t, |s| s.opacity = 50);
    mode(dir.path(), 0o700);
    std::fs::write(&config, "opacity = 60\n").unwrap();
    t.loaded = None;
    t.event(MAIN, Event::Focus(true), &mut ctx);
    assert_eq!(t.settings.opacity, 60, "a later edit of the file stands");

    let held = t.home.stop();
    apply(&mut t, |s| s.blink = false);
    mode(dir.path(), 0o500);
    drop(held);
    until("the write fails", || t.home.idle());
    mode(dir.path(), 0o700);
    apply(&mut t, |s| s.scrollback = 300);
    let want = Settings { opacity: 60, blink: false, scrollback: 300, ..Settings::default() };
    assert_eq!(settings::load(&config), want, "it goes out with the next");
}

#[test]
fn a_file_that_was_shut_at_the_start_keeps_its_settings_when_one_is_changed() {
    let mut ctx = test_ctx();
    let top = settings::Profile { name: "Top".into(), command: "htop".into() };
    let kept = Settings {
        shell: "/bin/sh".into(),
        scheme: "light".into(),
        profiles: vec![top],
        ..Settings::default()
    };
    type Row = (&'static str, bool, fn(&mut Settings), bool);
    let rows: [Row; 3] = [
        ("terminal.toml", false, |s| s.blink = false, false),
        ("", true, |s| s.blink = false, false),
        ("terminal.toml", true, |s| s.profiles.clear(), true),
    ];
    for (shut, back, edit, copied) in rows {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("reprise");
        let config = folder.join("terminal.toml");
        settings::save(&config, &kept).unwrap();
        let text = std::fs::read_to_string(&config).unwrap();
        mode(&folder.join(shut), 0);
        let state = dir.path().join("state.toml");
        let cmd = Some(argv(&["cat"]));
        let mut t = Terminal::open(home::Home::new(), config.clone(), state, cmd, None);
        t.start(repriseapp::waker());
        t.event(MAIN, Event::Focus(true), &mut ctx);
        let said = box_text(&t);
        assert!(said.contains("terminal.toml cannot be read"), "{said}");
        assert_eq!(t.settings, Settings::default());

        // The sheet goes on showing the defaults it opened on.
        let mut shown = Settings::default();
        shown.profiles.push(settings::Profile::default());
        let mut want = shown.clone();
        edit(&mut want);
        mode(&folder.join(shut), 0o700);
        if back {
            t.event(MAIN, Event::Focus(true), &mut ctx);
            assert_eq!(t.settings, kept, "taken once it reads");
        }
        t.apply(Change::new(shown, want));
        let mut now = kept.clone();
        edit(&mut now);
        assert_eq!(settings::load(&config), now);
        assert_eq!(t.settings, now);
        // The file holds what the sheet showed of this one, so it needs no copy.
        apply(&mut t, |s| s.scheme = "dark".into());
        now.scheme = "dark".into();
        assert_eq!(settings::load(&config), now);
        let copy = std::fs::read_to_string(folder.join("terminal.toml.bad")).ok();
        assert_eq!(copy, copied.then_some(text));
        assert!(!folder.join("terminal.toml.bad-2").exists());
    }
}

#[test]
fn a_broken_file_keeps_the_live_settings() {
    let dir = tempfile::tempdir().unwrap();
    let live = Settings {
        scrollback: 300,
        profiles: vec![settings::Profile { name: "Top".into(), command: "htop".into() }],
        ..Settings::default()
    };
    let mut t = in_dir(dir.path(), live.clone());
    let mut ctx = themed_ctx(Theme::default());
    for text in [
        "scrollback = 500\nsize = [",
        "scrollback = 500\nsize = 10.5",
        "scrollback = 500\n[[profiles]]\nname = \"Top\"\ncommand = 5",
    ] {
        std::fs::write(dir.path().join("config.toml"), text).unwrap();
        t.loaded = None;
        t.event(MAIN, Event::Focus(true), &mut ctx);
        assert_eq!(t.settings, live, "{text}");
    }
    apply(&mut t, |s| s.blink = false);
    let want = Settings { scrollback: 500, blink: false, ..live };
    assert_eq!(settings::load(&t.config), want, "the live profiles stay");
    assert_eq!(t.settings, want);
}

#[test]
fn the_cells_grow_with_the_text_size_and_zoom_from_the_100_percent_size() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let ((cols, rows), _) = t.w.fitted.unwrap();
    let px = t.settings.size_px();
    let cells = |t: &Terminal, px| {
        let m = termgrid::metrics(&t.font, px, 1);
        (m.cell_w, m.cell_h)
    };

    ctx.text_size = 200;
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let ((cols2, rows2), cell) = t.w.fitted.unwrap();
    assert_eq!(cell, cells(&t, 2 * px));
    assert!(cols2 < cols && rows2 < rows);

    t.event(MAIN, key(u32::from(b'='), true, false), &mut ctx);
    assert_eq!(t.px, px + 1);
    assert_eq!(t.w.fitted.unwrap().1, cells(&t, 2 * (px + 1)));
}

#[test]
fn the_window_opens_at_80_by_24_cells_of_the_text_size() {
    let ctx = test_ctx();
    let nowhere = Path::new(NOWHERE).join("state.toml");
    for pct in [100, 200] {
        let t = Terminal::with_state(Settings::default(), None, nowhere.clone(), pct);
        let m = termgrid::metrics(&t.font, text_px(t.settings.size_px(), pct), 1);
        let (w, h) = t.initial_size(&ctx);
        assert!(w >= 80 * m.cell_w && h >= 24 * m.cell_h, "{pct}%: {w}x{h}");
    }
}

#[test]
fn a_window_sized_by_hand_grows_with_the_text_live_and_when_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings::default());
    t.cmd = Some(argv(&["sleep", "600"]));
    t.start(repriseapp::waker());
    let mut t = caption_tabs(t);
    let mut ctx = test_ctx();
    ctx.size = (900, 500);
    t.event(MAIN, Event::Resized, &mut ctx);
    t.draw(MAIN, &mut Canvas::new(900, 500), &ctx);
    t.event(MAIN, keys(NEW_TAB), &mut ctx);

    ctx.text_size = 200;
    t.event(MAIN, Event::Resized, &mut ctx);
    assert_eq!(t.initial_size(&ctx), (1800, 1000));
    assert_eq!(t.children(&ctx)[0].size, (1800, 1000), "a tab in a window of its own");

    t.quit();
    let next = in_dir(dir.path(), Settings::default());
    for (percent, size) in [(100, (900, 500)), (200, (1800, 1000))] {
        ctx.text_size = percent;
        assert_eq!(next.initial_size(&ctx), size, "opened again at {percent}%");
    }
}

#[test]
fn the_text_size_from_the_file_stays_in_the_zoom_range() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings { size: 0, ..Settings::default() });
    let px = fontdlg::px;
    assert_eq!((t.px, t.settings.size), (px(SIZE_PT.0), SIZE_PT.0));
    t.take(Settings { size: 5000, ..Settings::default() });
    assert_eq!((t.px, t.settings.size), (px(SIZE_PT.1), SIZE_PT.1));
    assert!(ZOOM.0 <= px(SIZE_PT.0) && px(SIZE_PT.1) <= ZOOM.1);
    assert!(px(SIZE_PT.0 - 1) < ZOOM.0 && px(SIZE_PT.1 + 1) > ZOOM.1);
}

#[test]
fn a_reload_from_a_child_window_redraws_the_main_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = in_dir(dir.path(), Settings::default());
    let mut ctx = themed_ctx(Theme::default());
    assert!(!t.event(FIND, Event::Focus(true), &mut ctx).redraw_all, "nothing changed");
    let s = Settings { scheme: "dark".into(), ..Settings::default() };
    settings::save(&dir.path().join("config.toml"), &s).unwrap();
    assert!(t.event(FIND, Event::Focus(true), &mut ctx).redraw_all);
    assert_eq!(t.settings.scheme, "dark");
}

#[test]
fn only_a_switch_ends_the_search() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.spawn_tab(&launch(&["cat"]), None).unwrap();
    t.w.tabs.select(0);
    t.w.tabs.list[0].find("x", false, true);
    let (x, y) = centre(t.chrome_layout(&ctx).strip.tabs[0]);
    t.event(MAIN, press(x, y, BTN_LEFT), &mut ctx);
    assert!(t.w.tabs.list[0].searching(), "a click on the open tab keeps it");
    t.waker = None;
    t.event(MAIN, key(0x54, true, true), &mut ctx);
    assert_eq!(t.w.tabs.list.len(), 2, "no tab could start");
    assert!(t.w.tabs.list[0].searching(), "a failed new tab keeps it");
}

#[test]
fn a_palette_query_answers_the_palette_colour() {
    let ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", "printf '\\033]4;196;?\\007\\033]4;244;?\\007'; sleep 600"]);
    let scheme = t.scheme(&ctx.theme);
    let answers =
        |t: &Terminal| String::from_utf8(t.w.tabs.list[0].written.borrow().concat()).unwrap();
    until("both queries are answered", || {
        t.w.tabs.list[0].pump(&scheme);
        answers(&t).matches("\x1b]4;").count() == 2
    });
    let text = answers(&t);
    assert!(text.contains("4;196;rgb:ffff/0000/0000"), "196 is the cube's red: {text:?}");
    assert!(text.contains("4;244;rgb:8080/8080/8080"), "244 is a grey ramp step: {text:?}");
}

#[test]
fn a_long_title_is_cut() {
    let mut ctx = test_ctx();
    let script =
        "printf '\\033]0;'; head -c 5000 /dev/zero | tr '\\0' x; printf '\\007'; sleep 600";
    let mut t = terminal(&["sh", "-c", script]);
    until("the title arrives", || {
        t.event(MAIN, Event::Wake, &mut ctx);
        t.w.tabs.list[0].title().starts_with('x')
    });
    assert_eq!(t.w.tabs.list[0].title(), "x".repeat(tab::TITLE_MAX));
}

/// Tab 0's title once a wake and a foreground reread have run, until `want`.
fn title_until(t: &mut Terminal, ctx: &mut Ctx, what: &str, want: &str) {
    until(what, || {
        t.event(MAIN, Event::Wake, ctx);
        t.w.tabs.list[0].fg_tick();
        t.w.tabs.list[0].title() == want
    });
}

#[test]
fn a_program_in_the_foreground_names_its_tab_and_the_shell_s_title_returns_after_it() {
    let mut ctx = test_ctx();
    let dir = tempfile::tempdir().unwrap();
    let (go, fifo) = (dir.path().join("go"), dir.path().join("fifo"));
    reprisebus::testbus::mkfifo(&fifo);
    let script = format!(
        "printf '\\033]0;shell\\007'; while [ ! -e '{}' ]; do sleep 0.05; done; \
         set -m; cat '{}' >/dev/null; set +m; echo; exec cat",
        go.display(),
        fifo.display()
    );
    let mut t = terminal(&["/bin/sh", "-c", &script]);
    title_until(&mut t, &mut ctx, "the shell's title", "shell");
    std::fs::write(&go, "").unwrap();
    title_until(&mut t, &mut ctx, "the job names the tab", "cat fifo");
    until("the job opens the fifo", || {
        use std::os::unix::fs::OpenOptionsExt;
        let opened =
            (std::fs::OpenOptions::new().write(true)).custom_flags(libc::O_NONBLOCK).open(&fifo);
        match opened {
            Ok(_) => true,
            Err(e) if e.raw_os_error() == Some(libc::ENXIO) => false,
            Err(e) => panic!("opening {}: {e}", fifo.display()),
        }
    });
    title_until(&mut t, &mut ctx, "the shell's title after the job", "shell");
}

#[test]
fn a_title_the_foreground_program_sets_stays_while_it_runs() {
    let mut ctx = test_ctx();
    let child = "printf '\\033]0;own\\007'; sleep 600";
    let mut t = terminal(&["/bin/sh", "-c", &format!("set -m; sh -c \"{child}\"")]);
    title_until(&mut t, &mut ctx, "the program's title", "own");
    for _ in 0..3 {
        t.w.tabs.list[0].fg_tick();
    }
    assert_eq!(t.w.tabs.list[0].title(), "own");
}

#[test]
fn a_program_s_clipboard_store_is_copied() {
    let mut ctx = test_ctx();
    let script =
        "printf '\\033]52;c;aGVsbG8=\\007\\033]52;p;d29ybGQ=\\007\\033]52;c;?\\007'; sleep 600";
    let mut t = terminal(&["sh", "-c", script]);
    t.event(MAIN, Event::Focus(true), &mut ctx);
    let (mut copy, mut primary) = (None, None);
    until("both stores arrive", || {
        let reply = t.event(MAIN, Event::Wake, &mut ctx);
        copy = reply.copy.or(copy.take());
        primary = reply.copy_primary.or(primary.take());
        copy.is_some() && primary.is_some()
    });
    assert_eq!(copy.as_deref(), Some("hello"));
    assert_eq!(primary.as_deref(), Some("world"));
    assert!(t.w.tabs.list[0].written.borrow().is_empty(), "a load request is not answered");
}

const STORE_THEN_DONE: &str = "printf '\\033]52;c;aGVsbG8=\\007\\033]0;done\\007'; sleep 600";

/// What `t` copies until tab `tab` takes the title its program sets after its store.
fn copied_until_done(t: &mut Terminal, ctx: &mut Ctx, tab: usize) -> Option<String> {
    let mut copy = None;
    until("the title after the store arrives", || {
        copy = t.event(MAIN, Event::Wake, ctx).copy.or(copy.take());
        t.w.tabs.list[tab].title() == "done"
    });
    copy
}

#[test]
fn a_store_from_an_unfocused_window_is_dropped() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", STORE_THEN_DONE]);
    assert_eq!(copied_until_done(&mut t, &mut ctx, 0), None);
}

#[test]
fn a_store_from_a_background_tab_is_dropped() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", STORE_THEN_DONE]);
    t.event(MAIN, Event::Focus(true), &mut ctx);
    t.spawn_tab(&launch(&["sleep", "600"]), None).unwrap();
    assert_eq!(t.w.tabs.strip.open, 1);
    assert_eq!(copied_until_done(&mut t, &mut ctx, 0), None);
}

#[test]
fn partial_damage_is_exact() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    let (w, h) = ctx.size;
    let mut c = Canvas::new(w as u32, h as u32);
    t.draw(MAIN, &mut c, &ctx);
    assert_eq!(c.take_damage(), None, "the first frame is drawn whole");
    t.draw(MAIN, &mut c, &ctx);
    assert_eq!(c.take_damage(), Some(vec![Rect::default()]), "an unchanged frame damages nothing");

    let m = t.metrics(1);
    let grid = chrome::grid_rect(&ctx, false);
    let row = |r: i32| Rect::new(grid.x, grid.y + r * m.cell_h, grid.width, m.cell_h);
    let cursor_row = |t: &Terminal| {
        t.w.tabs.current().unwrap().with_term(|term| term.grid().cursor.point.line.0)
    };
    t.w.tabs.current().unwrap().write(b"x".as_slice().into());
    until("cat's echo shows", || row_text(&t, 0) == "x" && cursor_row(&t) == 0);
    t.draw(MAIN, &mut c, &ctx);
    let gap = t.chrome_layout(&ctx).gap;
    assert_eq!(c.take_damage(), Some(vec![row(0), gap]));

    t.w.tabs.current().unwrap().write(b"\n".as_slice().into());
    until("cat writes the line back", || row_text(&t, 1) == "x" && cursor_row(&t) == 2);
    t.draw(MAIN, &mut c, &ctx);
    assert_eq!(
        c.take_damage(),
        Some(vec![row(0), row(1), row(2), gap]),
        "the row the cursor left, the new line, the row it entered"
    );

    t.w.chrome.dirty = true;
    t.draw(MAIN, &mut c, &ctx);
    let band = chrome::band_height(&ctx.theme, false);
    assert_eq!(
        c.take_damage(),
        Some(vec![Rect::new(0, 0, w, band)]),
        "a chrome change damages only the band"
    );

    let ctx = themed_ctx(reprisekit::interfaces::theme_for(Interface::Glass));
    let (w, h) = ctx.size;
    let mut c = Canvas::new(w as u32, h as u32);
    let band = chrome::band_height(&ctx.theme, false);
    for frame in 0..3 {
        t.draw(MAIN, &mut c, &ctx);
        assert_eq!(c.take_glass_top(), band, "frame {frame} reports the glass band");
        if frame > 0 {
            assert_eq!(c.take_damage(), Some(vec![Rect::default()]), "frame {frame} is kept");
        } else {
            c.take_damage();
        }
    }
    let mut blank = Canvas::new(w as u32, h as u32);
    t.draw(MAIN, &mut blank, &ctx);
    assert!(blank.pixels == c.pixels, "a blank canvas is drawn whole");
}

/// [`terminal`] with its tabs in the caption.
fn captioned(cmd: &[&str]) -> Terminal {
    caption_tabs(terminal(cmd))
}

fn caption_tabs(mut t: Terminal) -> Terminal {
    t.settings.tab_position = TabPosition::Caption;
    t.tab_groups = true;
    t.w.caption = t.caption_mode();
    t
}

const NEW_TAB: (u32, bool, bool) = (0x54, true, true);
const CLOSE_TAB: (u32, bool, bool) = (0x57, true, true);
const FIND_KEY: (u32, bool, bool) = (0x46, true, true);

fn keys(k: (u32, bool, bool)) -> Event {
    key(k.0, k.1, k.2)
}

#[test]
fn in_caption_mode_a_new_tab_is_a_window_that_joins_this_ones_group() {
    let mut ctx = test_ctx();
    let mut t = captioned(&["cat"]);
    let (second, third, fourth) =
        (repriseapp::window_id(1), repriseapp::window_id(2), repriseapp::window_id(3));
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    assert_eq!(t.order, [MAIN, second]);
    assert_eq!(t.parent(second), None);
    assert_eq!(t.tab_with(second), Some(MAIN));
    assert!(t.children(&ctx).iter().any(|c| c.id == second && !c.fixed && !c.modal));
    assert_eq!(t.pane(MAIN).unwrap().tabs.list.len(), 1);
    assert_eq!(t.pane(second).unwrap().tabs.list.len(), 1);
    t.event(second, keys(NEW_TAB), &mut ctx);
    assert_eq!(t.order, [MAIN, second, third]);
    assert_eq!(t.tab_with(third), Some(second));
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    assert_eq!(
        t.order,
        [MAIN, fourth, second, third],
        "a new tab goes right after the window it came from"
    );
}

#[test]
fn ctrl_tab_in_caption_mode_raises_the_next_window_going_round() {
    let mut ctx = test_ctx();
    let mut t = captioned(&["cat"]);
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    t.event(repriseapp::window_id(1), keys(NEW_TAB), &mut ctx);
    let (second, third) = (repriseapp::window_id(1), repriseapp::window_id(2));
    let next = |t: &mut Terminal, ctx: &mut Ctx, win, shift| {
        t.event(win, key(0xff09, true, shift), ctx).raise
    };
    assert_eq!(next(&mut t, &mut ctx, MAIN, false), Some(second));
    assert_eq!(next(&mut t, &mut ctx, MAIN, true), Some(third), "back round");
    assert_eq!(next(&mut t, &mut ctx, third, false), Some(MAIN));
    assert_eq!(t.order.len(), 3, "raising opens and closes nothing");
}

#[test]
fn the_program_quits_with_its_last_window() {
    let mut ctx = test_ctx();
    let mut t = captioned(&["cat"]);
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    let second = repriseapp::window_id(1);
    assert!(!t.event(MAIN, keys(CLOSE_TAB), &mut ctx).quit);
    assert!(t.hidden(), "the first window closes");
    assert_eq!(t.order, [second]);
    assert!(t.children(&ctx).iter().any(|c| c.id == second));
    let reply = t.event(second, keys(CLOSE_TAB), &mut ctx);
    assert!(quits(&mut t, reply));
}

#[test]
fn find_and_options_open_over_the_window_that_asked() {
    let mut ctx = test_ctx();
    let mut t = captioned(&["cat"]);
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    let second = repriseapp::window_id(1);
    t.event(second, keys(FIND_KEY), &mut ctx);
    assert_eq!(t.parent(FIND), Some(second));
    t.event(MAIN, keys(FIND_KEY), &mut ctx);
    assert_eq!(t.parent(FIND), Some(MAIN), "an open Find moves to the window that asks");
    assert!(t.enter(second));
    t.open_options();
    assert_eq!(t.parent(OPTIONS), Some(second));
    assert_eq!(t.parent(PROFILE), Some(OPTIONS));
    assert_eq!(t.parent(FONT), Some(OPTIONS));
    t.event(second, keys(CLOSE_TAB), &mut ctx);
    assert_eq!(t.parent(OPTIONS), Some(MAIN), "Options moves to a window still open");
    assert!(t.find.is_some());
}

#[test]
fn the_shortcut_again_brings_an_open_options_or_find_forward() {
    const SETTINGS_KEY: (u32, bool, bool) = (0x2c, true, true);
    let mut ctx = test_ctx();
    let mut t = captioned(&["cat"]);
    let first = t.event(MAIN, keys(SETTINGS_KEY), &mut ctx);
    assert_eq!(first.raise, None, "a new sheet opens in front");
    let again = t.event(MAIN, keys(SETTINGS_KEY), &mut ctx);
    assert_eq!(again.raise, Some(OPTIONS));
    let add = propsheet::Event::Page(2, form::Event::Pressed("add"));
    t.options.as_mut().unwrap().event(add);
    assert_eq!(t.open_options().raise, Some(PROFILE), "the box open over it");

    assert_eq!(t.event(MAIN, keys(FIND_KEY), &mut ctx).raise, None);
    t.find.as_mut().unwrap().1.set_focus(None);
    let again = t.event(MAIN, keys(FIND_KEY), &mut ctx);
    assert_eq!(again.raise, Some(FIND));
    assert!(t.find.as_ref().unwrap().1.focus().is_some(), "Find what takes the keyboard");
}

#[test]
fn in_caption_mode_a_close_request_asks_about_its_tab_over_its_window() {
    let mut ctx = test_ctx();
    let mut t = captioned(&["cat"]);
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    let second = repriseapp::window_id(1);
    assert!(t.enter(second));
    t.w.tabs.list[0].write(b"sleep 30\n".as_slice().into());
    until("sleep holds the foreground", || t.pane(second).unwrap().tabs.list[0].busy());
    let pid = t.pane(second).unwrap().tabs.list[0].pid();
    t.event(second, Event::CloseRequest, &mut ctx);
    let (what, asking) = question(&t, second).expect("the close asks");
    assert_eq!(what, Asking::Tab(pid));
    assert_eq!(t.parent(asking), Some(second));
    t.event(asking, key(keysym::RETURN, false, false), &mut ctx);
    assert_eq!(t.order, [MAIN]);
}

#[test]
fn each_window_asks_its_own_question_while_another_is_up() {
    let mut ctx = test_ctx();
    let mut t = captioned(&["cat"]);
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    let second = repriseapp::window_id(1);
    assert!(t.enter(second));
    t.w.tabs.list[0].write(b"sleep 30\n".as_slice().into());
    until("sleep holds the foreground", || t.pane(second).unwrap().tabs.list[0].busy());
    let pid = t.pane(second).unwrap().tabs.list[0].pid();
    t.event(second, keys(CLOSE_TAB), &mut ctx);
    t.event(MAIN, Event::Pasted("echo a\necho b\n".into()), &mut ctx);

    let (what, paste) = question(&t, MAIN).expect("the paste asks over the first window");
    assert!(matches!(what, Asking::Paste { .. }), "{what:?}");
    assert_eq!(t.parent(paste), Some(MAIN));
    let (what, close) = question(&t, second).expect("the close question stays up");
    assert_eq!(what, Asking::Tab(pid));
    assert_eq!(t.parent(close), Some(second));
    let ids: Vec<WinId> = t.children(&ctx).iter().map(|c| c.id).collect();
    assert!(ids.contains(&paste) && ids.contains(&close), "{ids:?}");

    settle(&mut t, MAIN);
    t.event(paste, key(keysym::RETURN, false, false), &mut ctx);
    let written = t.pane(MAIN).unwrap().tabs.list[0].written.borrow().concat();
    assert_eq!(written, b"echo a\recho b\r");
    assert_eq!(question(&t, second).map(|(w, _)| w), Some(Asking::Tab(pid)));
    t.event(close, key(keysym::RETURN, false, false), &mut ctx);
    assert_eq!(t.order, [MAIN]);
}

#[test]
fn a_tab_position_change_reaches_new_windows_only() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    t.tab_groups = true;
    t.take(Settings { tab_position: TabPosition::Caption, ..t.settings.clone() });
    assert!(t.caption_mode());
    assert!(!t.w.caption);
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    assert_eq!(t.w.tabs.list.len(), 2);
    assert_eq!(t.order, [MAIN]);
}

#[test]
fn without_the_compositor_s_tab_groups_the_tabs_stay_below_the_toolbar() {
    let nowhere = Path::new(NOWHERE);
    let settings = Settings {
        shell: "/bin/sh".into(),
        tab_position: TabPosition::Caption,
        ..Settings::default()
    };
    let mut t =
        Terminal::with_state(settings, Some(argv(&["cat"])), nowhere.join("state.toml"), 100);
    t.start(repriseapp::waker());
    assert!(!t.w.caption);
}

fn release(x: i32, y: i32) -> Event {
    Event::Pointer(PointerInput::Release { x, y, button: BTN_LEFT, mods: Mods::default() })
}

#[test]
fn the_grid_sits_a_gap_of_terminal_background_under_the_chrome_in_both_tab_modes() {
    for caption in [false, true] {
        let mut ctx = test_ctx();
        let mut t = match caption {
            true => captioned(&["cat"]),
            false => terminal(&["cat"]),
        };
        t.follow_scale(MAIN, 1, &mut ctx);
        let (w, h) = ctx.size;
        let mut c = Canvas::new(w as u32, h as u32);
        t.draw(MAIN, &mut c, &ctx);
        let lay = t.chrome_layout(&ctx);
        assert_eq!(lay.gap, Rect::new(0, lay.band, lay.bar.x, chrome::GRID_GAP));
        assert_eq!(lay.grid.y, lay.gap.bottom(), "caption {caption}");
        let bg = t.w.snap.bg;
        let want = 0xFF00_0000 | u32::from(bg.r) << 16 | u32::from(bg.g) << 8 | u32::from(bg.b);
        for y in lay.gap.y..lay.gap.bottom() {
            assert_eq!(c.get(w / 2, y), want, "caption {caption}: gap row {y}");
        }
    }
}

#[test]
fn in_caption_mode_the_toolbar_leads_with_new_tab_and_the_grid_takes_the_strip() {
    let mut ctx = test_ctx();
    let mut t = captioned(&["cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    let lay = t.chrome_layout(&ctx);
    assert_eq!(lay.band, lay.toolbar.height, "no strip under the toolbar");
    assert_eq!(lay.grid.y, lay.toolbar.height + chrome::GRID_GAP);
    assert!(matches!(t.w.chrome.bar.items[0], toolbar::Item::DropButton { id: chrome::NEW, .. }));
    let r = lay.fit.rects[0];
    let (arrow, main) = ((r.right() - 3, r.y + r.height / 2), (r.x + 4, r.y + r.height / 2));
    t.event(MAIN, press(arrow.0, arrow.1, BTN_LEFT), &mut ctx);
    assert!(t.w.chrome.menu.is_some());
    t.event(MAIN, key(keysym::ESCAPE, false, false), &mut ctx);
    assert!(t.w.chrome.menu.is_none());
    t.event(MAIN, press(main.0, main.1, 0x111), &mut ctx);
    assert!(t.w.chrome.menu.is_some(), "a right-click opens it too");
    t.event(MAIN, key(keysym::ESCAPE, false, false), &mut ctx);
    t.event(MAIN, press(main.0, main.1, BTN_LEFT), &mut ctx);
    t.event(MAIN, release(main.0, main.1), &mut ctx);
    assert_eq!(t.order.len(), 2);
}

#[test]
fn the_caption_mode_toolbar_pins_in_every_interface() {
    // DejaVu Sans Mono is in the test fonts; the faces tried before it are the machine's.
    let mono = || Settings { font: "DejaVu Sans Mono".into(), ..Settings::default() };
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = caption_tabs(terminal_with(mono(), &["cat"]));
        t.follow_scale(MAIN, 1, &mut ctx);
        let mut c = Canvas::new(640, 400);
        t.draw(MAIN, &mut c, &ctx);
        let band = t.chrome_layout(&ctx).band;
        let mut top = Canvas::new(640, band as u32);
        top.blit_canvas(0, 0, &c);
        got.push((format!("{i:?}"), fnv(&top)));
    }
    reprisekit::check_pins!("caption_mode_toolbar", &got);
}

#[test]
fn output_in_one_caption_tab_redraws_only_its_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = test_ctx();
    let mut t = captioned(&["cat"]);
    t.config = dir.path().join("config.toml");
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    t.event(MAIN, keys(NEW_TAB), &mut ctx);
    let (second, third) = (repriseapp::window_id(1), repriseapp::window_id(2));
    assert_eq!(t.order, [MAIN, third, second]);
    let (w, h) = ctx.size;
    let mut c = Canvas::new(w as u32, h as u32);
    let mut settle = |t: &mut Terminal, ctx: &mut Ctx| {
        until("the windows are quiet", || {
            for w in [MAIN, second, third] {
                t.draw(w, &mut c, ctx);
            }
            t.event(MAIN, Event::Wake, ctx).redraw_wins.is_empty()
        });
    };
    for shell in [second, third] {
        t.enter(shell);
        until("the shell shows its prompt", || !row_text(&t, 0).trim().is_empty());
    }
    settle(&mut t, &mut ctx);
    assert!(t.event(MAIN, Event::Wake, &mut ctx).redraw_wins.is_empty());
    t.enter(second);
    t.w.tabs.list[0].write(b"hello\n".as_slice().into());
    let mut drawn = Vec::new();
    until("cat echoes", || {
        let reply = t.event(MAIN, Event::Wake, &mut ctx);
        assert!(!reply.redraw_all);
        drawn.extend(reply.redraw_wins);
        !drawn.is_empty()
    });
    assert_eq!(drawn, [second]);
    settle(&mut t, &mut ctx);

    t.enter(MAIN);
    t.open_options();
    let o = t.options.as_mut().unwrap();
    o.sheet.pages[0].set_check("blink", false);
    o.sheet.set_apply_enabled(true);
    let alt_a = Event::Key(KeyInput {
        sym: u32::from(b'a'),
        utf8: None,
        mods: Mods::ALT,
        edit: Some(reprisekit::textedit::EditKey::Insert("a".into())),
    });
    assert!(t.event(OPTIONS, alt_a, &mut ctx).redraw_all, "Apply draws every window");
    assert!(!t.settings.blink, "Apply took the settings");
    for w in [MAIN, second, third] {
        assert!(t.pane(w).unwrap().full, "{w:?} draws whole");
    }
}

#[test]
fn a_drop_types_its_paths_as_a_bracketed_paste_and_raises_the_window() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", "printf '\\033[?2004h'; echo ready; sleep 600"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the program asks for bracketed paste", || {
        t.w.tabs.current().unwrap().mode().contains(TermMode::BRACKETED_PASTE)
    });
    t.w.tabs.list[0].written.borrow_mut().clear();
    let reply = t.event(
        MAIN,
        Event::DragDrop {
            x: 10,
            y: 10,
            data: repriseapp::Dropped::Files(vec!["/home/u/a b".into(), "/home/u/c".into()]),
            action: repriseapp::DragAction::Ask,
            source: repriseapp::Actions { copy: true, move_: false, ask: true },
            drop: repriseapp::DropId(0),
        },
        &mut ctx,
    );
    assert_eq!(
        t.w.tabs.list[0].written.borrow().concat(),
        b"\x1b[200~'/home/u/a b' /home/u/c \x1b[201~"
    );
    assert_eq!(reply.raise, Some(MAIN));
    assert_eq!(reply.answer_drop, Some(Some(repriseapp::DragAction::Copy)));
}

#[test]
fn bel_rings_the_window_s_bell_once_per_gap() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sleep", "600"]);
    let bel = |t: &Terminal, bytes: &[u8]| {
        let mut parser: alacritty_terminal::vte::ansi::Processor = Default::default();
        t.w.tabs.list[0].with_term(|term| parser.advance(term, bytes))
    };
    bel(&t, b"a\x07b\x07\x07");
    assert_eq!(t.event(MAIN, Event::Wake, &mut ctx).bell, Some(MAIN));
    assert_eq!(t.event(MAIN, Event::Wake, &mut ctx).bell, None, "rung once");
    bel(&t, b"\x07");
    assert_eq!(t.event(MAIN, Event::Wake, &mut ctx).bell, None);
}

/// A terminal at scale 1 showing `see `, then `text` linked to `uri`, then ` now`.
fn linked(settings: Settings, uri: &str, text: &str, ctx: &mut Ctx) -> Terminal {
    let script =
        format!("printf 'see \\033]8;;{uri}\\033\\\\{text}\\033]8;;\\033\\\\ now'; exec cat");
    let mut t = terminal_with(settings, &["sh", "-c", &script]);
    t.follow_scale(MAIN, 1, ctx);
    let line = format!("see {text} now");
    until("the linked line shows", || row_text(&t, 0) == line);
    t
}

fn ctrl_click(t: &mut Terminal, ctx: &mut Ctx, col: i32) -> Reply {
    let (x, y) = cell_point(t, ctx, col, 0, false);
    let ctrl = Mods::CTRL;
    let press = PointerInput::Press { x, y, button: BTN_LEFT, time: 0, mods: ctrl };
    let reply = pointer(t, ctx, press);
    let release = PointerInput::Release { x, y, button: BTN_LEFT, mods: ctrl };
    pointer(t, ctx, release);
    reply
}

#[test]
fn ctrl_click_opens_a_link_whose_scheme_opens_and_ignores_any_other() {
    let mut ctx = test_ctx();
    let mut t = linked(Settings::default(), "https://example.org/a", "here", &mut ctx);
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let r = ctrl_click(&mut t, &mut ctx, 5);
    assert_eq!(r.spawn, [argv(&["xdg-open", "https://example.org/a"])]);
    assert!(ctrl_click(&mut t, &mut ctx, 1).spawn.is_empty(), "the text before it");

    let mut t = linked(Settings::default(), "ftp://x/y", "https://shown.example", &mut ctx);
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let r = ctrl_click(&mut t, &mut ctx, 8);
    assert!(r.spawn.is_empty(), "the link's scheme opens nothing, nor its text");

    let mut t = linked(Settings::default(), "file:///tmp/x.jar", "here", &mut ctx);
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let r = ctrl_click(&mut t, &mut ctx, 5);
    assert_eq!(
        (r.spawn.len(), r.handoffs),
        (0, 1),
        "a file link starts off the loop with its token"
    );
    assert_eq!(t.files, [(MAIN, "/tmp/x.jar".into())]);

    t.unopened.0.post((MAIN, "Viewer".into(), "Cannot run Viewer.".into()));
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(box_text(&t), "Cannot run Viewer.");
}

#[test]
fn the_right_click_menu_over_a_link_copies_its_address() {
    let mut ctx = test_ctx();
    let mut t = linked(Settings::default(), "https://example.org/a", "here", &mut ctx);
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let (x, y) = cell_point(&mut t, &ctx, 6, 0, false);
    t.event(MAIN, press(x, y, BTN_RIGHT), &mut ctx);
    let rows: Vec<String> = menu_rows(&mut t, &ctx).into_iter().map(|r| r.0).collect();
    assert_eq!(
        rows,
        ["Open Link", "Copy Link Address", "Copy", "Paste", "Select All", "Find...", "New Tab"]
    );
    for k in [keysym::DOWN, keysym::DOWN] {
        t.event(MAIN, key(k, false, false), &mut ctx);
    }
    let r = t.event(MAIN, key(keysym::RETURN, false, false), &mut ctx);
    assert_eq!(r.copy.as_deref(), Some("https://example.org/a"));
    assert!(r.spawn.is_empty());
    assert!(t.w.chrome.menu.is_none());
}

#[test]
fn the_right_click_menu_over_a_printed_address_opens_and_copies_it() {
    let mut ctx = test_ctx();
    let mut t = printed("see http://0.0.0.0:8000/ there", &mut ctx);
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let mut pick = |col: i32, downs: usize| {
        let (x, y) = cell_point(&mut t, &ctx, col, 0, false);
        t.event(MAIN, press(x, y, BTN_RIGHT), &mut ctx);
        let first = menu_rows(&mut t, &ctx).remove(0).0;
        for _ in 0..downs {
            t.event(MAIN, key(keysym::DOWN, false, false), &mut ctx);
        }
        let r = t.event(MAIN, key(keysym::RETURN, false, false), &mut ctx);
        (first, r)
    };
    let (first, r) = pick(8, 1);
    assert_eq!(first, "Open Link");
    assert_eq!(r.spawn, [["xdg-open", "http://0.0.0.0:8000/"]]);
    let (_, r) = pick(8, 2);
    assert_eq!(r.copy.as_deref(), Some("http://0.0.0.0:8000/"));
    assert_eq!(pick(1, 1).0, "Copy", "off the address");
}

#[test]
fn an_address_over_two_rows_or_with_wide_characters_is_whole() {
    let mut ctx = test_ctx();
    let long = format!("https://example.org/{}/end", "a".repeat(80));
    let wide = "http://example.org/写真/a";
    let script = format!("printf 'see {long} now\\n{wide} x'; exec cat");
    let mut t = terminal(&["sh", "-c", &script]);
    t.follow_scale(MAIN, 1, &mut ctx);
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    until("the long line takes two rows", || row_text(&t, 2).starts_with("http://example.org/写"));
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let uri = |cell| t.address_at(cell).map(|found| found.uri);
    for cell in [(4, 0), (t.w.snap.cols - 1, 0), (0, 1)] {
        assert_eq!(uri(cell).as_deref(), Some(&*long), "{cell:?}");
    }
    assert_eq!(uri((0, 0)), None, "the word before it");
    for col in [0, 19, 20, 22, 24] {
        assert_eq!(uri((col, 2)).as_deref(), Some(wide), "column {col}");
    }
    assert_eq!(uri((26, 2)), None, "the word past it");
}

/// The open menu's rows: label and whether it is live.
fn menu_rows(t: &mut Terminal, ctx: &Ctx) -> Vec<(String, bool)> {
    let mut tree = Tree::window("Terminal", ctx.size);
    t.access(MAIN, &mut tree, ctx);
    tree.nodes()
        .filter(|(_, n)| n.role() == Role::MenuItem)
        .map(|(_, n)| (n.label().unwrap_or_default().to_owned(), !n.is_disabled()))
        .collect()
}

fn letter(c: char) -> Event {
    let mut e = key(c as u32, false, false);
    if let Event::Key(k) = &mut e {
        k.utf8 = Some(c.to_string());
    }
    e
}

#[test]
fn the_right_click_menu_off_a_link_copies_pastes_and_selects_all() {
    let mut ctx = test_ctx();
    let mut t = linked(Settings::default(), "https://example.org/a", "here", &mut ctx);
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    let (x, y) = cell_point(&mut t, &ctx, 1, 0, false);
    t.event(MAIN, press(x, y, BTN_RIGHT), &mut ctx);
    let row = |l: &str, on| (l.to_owned(), on);
    assert_eq!(
        menu_rows(&mut t, &ctx),
        [
            row("Copy", false),
            row("Paste", true),
            row("Select All", true),
            row("Find...", true),
            row("New Tab", true),
        ],
        "Copy greys without a selection"
    );
    let r = t.event(MAIN, letter('a'), &mut ctx);
    assert!(t.w.chrome.menu.is_none());
    let all = r.copy_primary.expect("Select All offers the primary selection");
    assert_eq!(all.trim_end(), "see here now");

    t.event(MAIN, press(x, y, BTN_RIGHT), &mut ctx);
    assert_eq!(menu_rows(&mut t, &ctx)[0], row("Copy", true));
    let r = t.event(MAIN, letter('c'), &mut ctx);
    assert_eq!(r.copy.as_deref().map(str::trim_end), Some("see here now"));

    t.event(MAIN, press(x, y, BTN_RIGHT), &mut ctx);
    assert!(t.event(MAIN, letter('p'), &mut ctx).paste);
}

#[test]
fn the_key_that_a_right_click_row_shows_runs_the_row() {
    let mut ctx = test_ctx();
    for row in 0..5 {
        let mut ran = |by_key: bool| {
            let mut t = printed("one two", &mut ctx);
            t.event(MAIN, key(0x41, true, true), &mut ctx);
            t.event(MAIN, key(keysym::F10, false, true), &mut ctx);
            let press = if by_key {
                let mut tree = Tree::window("Terminal", ctx.size);
                t.access(MAIN, &mut tree, &ctx);
                let mut rows = tree.nodes().filter(|(_, n)| n.role() == Role::MenuItem);
                let shown = rows.nth(row).and_then(|(_, n)| n.keyboard_shortcut());
                let letter = shown.and_then(|k| k.strip_prefix("Ctrl+Shift+")?.chars().next());
                t.event(MAIN, key(keysym::ESCAPE, false, false), &mut ctx);
                key(letter.expect("a key on each row") as u32, true, true)
            } else {
                for _ in 0..row {
                    t.event(MAIN, key(keysym::DOWN, false, false), &mut ctx);
                }
                key(keysym::RETURN, false, false)
            };
            let r = t.event(MAIN, press, &mut ctx);
            let find = t.children(&ctx).iter().any(|c| c.id == FIND);
            (r.copy, r.paste, r.copy_primary, find, t.w.tabs.list.len())
        };
        assert_eq!(ran(true), ran(false), "row {row}");
    }
}

#[test]
fn hovering_a_link_underlines_it_and_a_rest_shows_its_uri() {
    let mut ctx = test_ctx();
    let mut t = linked(Settings::default(), "https://example.org/a", "here", &mut ctx);
    let mut c = Canvas::new(640, 400);
    t.draw(MAIN, &mut c, &ctx);
    let underlined = |t: &Terminal| -> Vec<bool> {
        let row = t.w.snap.row(0);
        (0..12).map(|i| row[i].flags.contains(termgrid::Flags::UNDERLINE)).collect()
    };
    let linked: Vec<bool> = (0..12).map(|i| (4..8).contains(&i)).collect();
    let row = t.w.snap.row(0);
    let dotted: Vec<bool> = (0..12).map(|i| row[i].flags.contains(termgrid::Flags::LINK)).collect();
    assert_eq!(dotted, linked);
    assert_eq!(underlined(&t), [false; 12]);

    let (x, y) = cell_point(&mut t, &ctx, 5, 0, false);
    let r = pointer(&mut t, &mut ctx, PointerInput::Motion { x, y });
    assert!(r.redraw && r.tick, "the link lights and its tip waits");
    t.draw(MAIN, &mut c, &ctx);
    assert_eq!(underlined(&t), linked);
    assert_eq!(t.tip(), None, "not before the rest");
    t.w.mouse.tips.age(std::time::Duration::from_millis(600));
    assert!(t.event(MAIN, Event::Tick, &mut ctx).redraw);
    assert_eq!(t.tip(), Some(("example.org\nhttps://example.org/a".into(), (x, y))));
    t.event(MAIN, key(keysym::LEFT, false, false), &mut ctx);
    assert_eq!(t.tip(), None);
    pointer(&mut t, &mut ctx, PointerInput::Motion { x: x + 1, y });
    t.w.mouse.tips.age(std::time::Duration::from_millis(600));
    t.event(MAIN, Event::Tick, &mut ctx);
    assert!(t.tip().is_some());
    t.event(MAIN, press(x, y, BTN_RIGHT), &mut ctx);
    assert_eq!(t.tip(), None);
    t.event(MAIN, key(keysym::ESCAPE, false, false), &mut ctx);

    let (x, y) = cell_point(&mut t, &ctx, 1, 0, false);
    let r = pointer(&mut t, &mut ctx, PointerInput::Motion { x, y });
    assert!(r.redraw && !r.tick);
    assert_eq!(t.tip(), None);
    t.draw(MAIN, &mut c, &ctx);
    assert_eq!(underlined(&t), [false; 12]);
}

#[test]
fn a_links_tip_names_its_host_within_the_window_and_goes_when_another_link_comes_under_it() {
    let mut ctx = test_ctx();
    let hidden = format!("https://bank.example/{}", "a".repeat(300));
    let first = format!("https://bank.example:{}@evil.test/", "a".repeat(300));
    let script = format!(
        "printf '\\033]8;;{first}\\033\\\\here\\033]8;;\\033\\\\'; read x; \
         printf '\\033[H\\033]8;;{hidden}\\033\\\\here\\033]8;;\\033\\\\'; sleep 600"
    );
    let mut t = terminal(&["sh", "-c", &script]);
    t.follow_scale(MAIN, 1, &mut ctx);
    let on = |t: &Terminal| t.w.tabs.current().unwrap().link_at((1, 0));
    until("the link shows", || on(&t).is_some_and(|l| l.uri() == first));
    t.event(MAIN, Event::Wake, &mut ctx);
    let (x, y) = cell_point(&mut t, &ctx, 1, 0, false);
    pointer(&mut t, &mut ctx, PointerInput::Motion { x, y });
    t.w.mouse.tips.age(std::time::Duration::from_millis(600));
    t.event(MAIN, Event::Tick, &mut ctx);
    let (text, _) = t.tip().expect("the tip");
    assert_eq!(text.lines().next(), Some("evil.test"), "where a click leads");
    let (w, h) = ctx.size;
    let mut c = Canvas::new(w as u32 + 200, h as u32);
    t.draw_tip(&mut c, &ctx);
    let past = Rect::new(w, 0, 200, h);
    assert!(c.copy_rect(past).pixels.iter().all(|px| *px == 0));

    t.w.tabs.current().unwrap().write(b"\n".as_slice().into());
    until("another link lies there", || on(&t).is_some_and(|l| l.uri() == hidden));
    t.event(MAIN, Event::Wake, &mut ctx);
    assert_eq!(t.tip(), None);
    t.w.mouse.tips.age(std::time::Duration::from_millis(600));
    t.event(MAIN, Event::Tick, &mut ctx);
    let (text, _) = t.tip().expect("the new link's tip");
    assert_eq!(text.lines().next(), Some("bank.example"));
}

#[test]
fn a_linked_line_pins_plain_and_hovered_in_every_interface() {
    let mono = Settings { font: "DejaVu Sans Mono".into(), ..Settings::default() };
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = linked(mono.clone(), "https://example.org/a", "here", &mut ctx);
        for s in [1, 2] {
            t.follow_scale(MAIN, s, &mut ctx);
            let mut c = Canvas::with_scale(640, 400, s);
            t.draw(MAIN, &mut c, &ctx);
            let m = t.metrics(s);
            let g = chrome::grid_rect(&ctx, false);
            let row = Rect::new(0, g.y, 640, (m.cell_h + s - 1) / s);
            got.push((format!("{i:?} {s}"), fnv_in(&c, row)));
            let (x, y) = (g.x + (5 * m.cell_w + m.cell_w / 2) / s, g.y + m.cell_h / 2 / s);
            pointer(&mut t, &mut ctx, PointerInput::Motion { x, y });
            t.draw(MAIN, &mut c, &ctx);
            got.push((format!("{i:?} hover {s}"), fnv_in(&c, row)));
            pointer(&mut t, &mut ctx, PointerInput::Leave);
        }
    }
    reprisekit::check_pins!("linked_line", &got);
}

#[test]
fn every_control_in_the_window_and_the_find_box_has_a_name() {
    let ctx = test_ctx();
    let mut t = terminal(&["cat"]);
    let mut found = Vec::new();
    let mut tree = Tree::window("Terminal", ctx.size);
    t.access(MAIN, &mut tree, &ctx);
    found.extend(tree.unnamed().into_iter().map(|n| format!("main: {n}")));
    t.open_find();
    let mut tree = Tree::window("Find", ctx.size);
    t.access(FIND, &mut tree, &ctx);
    found.extend(tree.unnamed().into_iter().map(|n| format!("find: {n}")));
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn a_dark_console_draws_its_scrollbar_in_the_looks_dark_mode() {
    use reprisekit::interfaces::blue_theme_in;
    let blue = blue_theme_in(reprisekit::blue::Variant::Blue, false);
    let ctx = themed_ctx(blue.clone());
    let bar_of = |scheme: &str, dark: fn() -> Option<Theme>| {
        let mut t =
            terminal_with(Settings { scheme: scheme.into(), ..Settings::default() }, &["cat"]);
        t.dark_theme = dark;
        let mut c = Canvas::new(640, 400);
        t.draw(MAIN, &mut c, &ctx);
        let bar = t.chrome_layout(&ctx).bar;
        (fnv_in(&c, bar), bar, t.w.snap.scrollback)
    };
    let night = || Some(blue_theme_in(reprisekit::blue::Variant::Blue, true));
    let (got, bar, sb) = bar_of("dark", night);
    let dark = night().unwrap();
    let mut want = Canvas::new(640, 400);
    let paint = Paint { s: 1, cs: &dark.colors, look: &dark.look, ..blue.paint() };
    termgrid::draw_bar(&mut want, &paint, bar, sb, None);
    assert_eq!(got, fnv_in(&want, bar), "the dark twin's bar");
    assert_ne!(got, bar_of("dark", || None).0, "the light bar differs");
    assert_eq!(bar_of("light", night).0, bar_of("light", || None).0);
}

fn printed(text: &str, ctx: &mut Ctx) -> Terminal {
    let script = format!("printf '{text}'; exec cat");
    let mut t = terminal(&["sh", "-c", &script]);
    t.follow_scale(MAIN, 1, ctx);
    until("the text shows", || row_text(&t, 0) == text);
    t.draw(MAIN, &mut Canvas::new(640, 400), ctx);
    t
}

#[test]
fn ctrl_shift_a_selects_everything_and_shift_f10_opens_the_menu_under_the_cursor() {
    let mut ctx = test_ctx();
    let mut t = printed("one two", &mut ctx);
    let r = t.event(MAIN, key(0x41, true, true), &mut ctx);
    assert_eq!(r.copy_primary.as_deref().map(str::trim), Some("one two"));
    t.event(MAIN, key(keysym::F10, false, true), &mut ctx);
    assert_eq!(
        menu_rows(&mut t, &ctx).first(),
        Some(&("Copy".to_owned(), true)),
        "Copy is live over the selection"
    );
    let mut tree = Tree::window("Terminal", ctx.size);
    t.access(MAIN, &mut tree, &ctx);
    let top = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::MenuItem)
        .filter_map(|(_, n)| n.bounds())
        .map(|b| b.y0 as i32)
        .min();
    let m = t.metrics(1);
    let g = chrome::grid_rect(&ctx, false);
    assert!(
        top.is_some_and(|y| (g.y + m.cell_h..g.y + 2 * m.cell_h).contains(&y)),
        "the menu opens under the cursor's row, not at {top:?}"
    );
    let r = t.event(MAIN, key(keysym::RETURN, false, false), &mut ctx);
    assert_eq!(
        r.copy.as_deref().map(str::trim),
        Some("one two"),
        "its first row is lit and Enter copies"
    );
    t.event(MAIN, key(keysym::MENU, false, false), &mut ctx);
    assert!(t.w.chrome.menu.is_some());
}

#[test]
fn closing_find_leaves_its_match_selected_for_copy() {
    let mut ctx = test_ctx();
    let mut t = printed("col1 col2 col3", &mut ctx);
    t.last_find.text = "COL2".into();
    t.event(MAIN, key(0x46, true, true), &mut ctx);
    t.event(FIND, key(keysym::RETURN, false, false), &mut ctx);
    assert!(question(&t, MAIN).is_none(), "the query is found");
    let r = t.event(FIND, key(keysym::ESCAPE, false, false), &mut ctx);
    assert!(t.children(&ctx).iter().all(|c| c.id != FIND));
    assert_eq!(r.copy_primary.as_deref(), Some("col2"));
    let r = t.event(MAIN, key(0x43, true, true), &mut ctx);
    assert_eq!(r.copy.as_deref(), Some("col2"), "Ctrl+Shift+C copies the match");
}

#[test]
fn f3_steps_to_the_next_match_and_shift_f3_back_while_find_has_the_keyboard() {
    let mut ctx = test_ctx();
    let mut t = printed("Col COL col", &mut ctx);
    t.last_find.text = "col".into();
    t.event(MAIN, key(0x46, true, true), &mut ctx);
    let mut found = Vec::new();
    for shift in [false, false, true, true] {
        t.event(FIND, key(keysym::F3, false, shift), &mut ctx);
        found.push(t.w.tabs.current().and_then(|tab| tab.select_match()).expect("a match"));
    }
    assert_eq!(found, ["Col", "COL", "Col", "col"]);
}

#[test]
fn with_the_cursor_hidden_shift_f10_opens_the_menu_on_the_last_row() {
    let mut ctx = test_ctx();
    let mut t = terminal(&["sh", "-c", "printf 'one\\033[?25l'; exec cat"]);
    t.follow_scale(MAIN, 1, &mut ctx);
    until("the text shows", || row_text(&t, 0) == "one");
    t.draw(MAIN, &mut Canvas::new(640, 400), &ctx);
    t.event(MAIN, key(keysym::F10, false, true), &mut ctx);
    let mut tree = Tree::window("Terminal", ctx.size);
    t.access(MAIN, &mut tree, &ctx);
    let bottom = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::MenuItem)
        .filter_map(|(_, n)| n.bounds())
        .map(|b| b.y1 as i32)
        .max();
    let m = t.metrics(1);
    let g = chrome::grid_rect(&ctx, false);
    let last = g.y + (t.w.snap.rows as i32 - 1) * m.cell_h;
    assert!(
        bottom.is_some_and(|y| y > last - 2 * m.cell_h),
        "the menu sits by the last row at {last}, not at the top: {bottom:?}"
    );
}
