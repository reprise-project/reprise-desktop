use super::lists::Took;
use super::read::{FdKind, OpenFile, Thread};
use super::*;
use crate::procfs::Status;
use crate::sample::Watch;
use crate::sockets::{Proto, Socket, State};
use crate::tests::{Sent, click_row, ctx, fnv, loaded, open, proc, sent, themed_ctx};
use crate::{Act, Page, TaskMgr, worker};
use reprise_taskmgr_helper::proto::Memory;
use repriseapp::{App, Event, KeyInput, MAIN, Mods, PointerInput, Reader};
use reprisekit::controls::form;
use reprisekit::interface::Interface;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::textedit::keysym;
use std::time::Duration;

fn reading() -> Reading {
    Reading {
        ppid: 1,
        state: 'S',
        priority: 20,
        nice: 0,
        user_secs: 75,
        system_secs: 3,
        run_secs: 3725,
        started: None,
        minflt: 1200,
        majflt: 3,
        exe: Got::Value("/usr/bin/notepad".into()),
        cwd: Got::Value("/home/u".into()),
        argv: vec!["/usr/bin/notepad".into(), "--flag".into()],
        unit: Some("app-reprise-reprise\\x2dnotepad-2ax1x0.scope".into()),
        sandbox: Got::Value(Sandbox::None),
        status: Status { rss: Some(40960), peak: Some(50000), swap: Some(0), nested: false },
        rollup: Some(Got::Value(Memory { rss: 40960, pss: 30000, private: 25000, shared: 12000 })),
        io: Got::Value(Io { read_bytes: 4 << 20, write_bytes: 1 << 20 }),
        oom_score: Some(667),
        threads: Got::Value(vec![
            thread(40, "notepad", 'S', 1000),
            thread(41, "gmain", 'S', 200),
            thread(43, "Render Thread", 'R', 5000),
        ]),
        files: Got::Value(vec![
            file(0, FdKind::Device, "/dev/null"),
            OpenFile {
                socket: Some(socket(Proto::Tcp, "192.168.1.20:43210", "93.184.216.34:443")),
                ..file(5, FdKind::Socket, "socket:[48211]")
            },
            file(3, FdKind::File, "/home/u/notes.txt"),
            file(9, FdKind::Other, "anon_inode:[eventfd]"),
        ]),
        files_cut: false,
        cpu_total: 10_000,
    }
}

fn thread(tid: i32, name: &str, state: char, ticks: u64) -> Thread {
    Thread { tid, name: name.into(), state, ticks }
}

fn socket(proto: Proto, local: &str, remote: &str) -> Socket {
    Socket {
        proto,
        local: local.parse().unwrap(),
        remote: remote.parse().unwrap(),
        state: State::Established,
        inode: 48211,
        uid: 1000,
        recv_queue: 0,
        send_queue: 0,
        tcp: None,
    }
}

fn file(fd: i32, kind: FdKind, target: &str) -> OpenFile {
    OpenFile { fd, kind, target: target.into(), socket: None }
}

fn open_tab(s: &mut Sheet, tab: Tab) {
    s.sheet.set_open(Tab::ALL.iter().position(|t| *t == tab).unwrap());
    s.sync_lists();
}

fn column(s: &Sheet, tab: Tab, col: usize) -> Vec<String> {
    let rows = match tab {
        Tab::Threads => &s.lists.threads.list.view.rows,
        _ => &s.lists.files.list.view.rows,
    };
    rows.iter().map(|r| r.cells[col].clone()).collect()
}

fn text(s: &Sheet, tab: Tab, id: &str) -> String {
    let i = Tab::ALL.iter().position(|t| *t == tab).unwrap();
    match s.sheet.pages[i].control(id) {
        Some(Control::Label { text, .. }) => text.clone(),
        Some(Control::Link { label, .. }) => label.clone(),
        Some(Control::Edit { edit, .. }) => edit.text().to_string(),
        Some(Control::Memo(m)) => m.edit.text(),
        other => panic!("{id}: {other:?}"),
    }
}

fn notepad() -> Sheet {
    let row = proc(40, "notepad", 1000, 3.0, 40_960);
    let mut s = Sheet::new(repriseapp::window_id(1), &row);
    s.show_row(&row, Some(&proc(1, "systemd", 0, 0.0, 12_000)));
    s
}

#[test]
fn a_reading_fills_the_general_and_performance_tabs() {
    let mut s = notepad();
    let now = Instant::now();
    s.show(now, &reading());
    let g = |id| text(&s, Tab::General, id);
    assert_eq!(g("name"), "notepad");
    assert_eq!(g("pid"), "40");
    assert_eq!(g("parent"), "systemd (1)");
    assert_eq!(g("user"), "u");
    assert_eq!(g("run_time"), "0:01:02:05");
    assert_eq!(g("state"), "Sleeping");
    assert_eq!(g("priority"), "20 (nice 0)");
    assert_eq!(g("exe"), "/usr/bin/notepad");
    assert_eq!(g("cwd"), "/home/u");
    assert_eq!(g("cmdline"), "/usr/bin/notepad \n--flag", "an argument a row");
    assert_eq!(g("unit"), "app-reprise-reprise\\x2dnotepad-2ax1x0.scope");
    assert_eq!(g("sandbox"), "None");
    let p = |id| text(&s, Tab::Performance, id);
    assert_eq!(p("cpu"), "3%");
    assert_eq!(p("user_time"), "0:00:01:15");
    assert_eq!(p("resident"), "40,960 K");
    assert_eq!(p("private"), "25,000 K");
    assert_eq!(p("proportional"), "30,000 K");
    assert_eq!(p("shared"), "12,000 K");
    assert_eq!(p("peak"), "50,000 K");
    assert_eq!(p("faults"), "1,200 minor, 3 major");
    assert_eq!(p("disk_read"), "4,096 K (0 KB/s)", "no rate before a second reading");
    assert_eq!(p("oom"), "667");

    let mut later = reading();
    later.io = Got::Value(Io { read_bytes: 6 << 20, write_bytes: 1 << 20 });
    s.show(now + Duration::from_secs(2), &later);
    let p = |id| text(&s, Tab::Performance, id);
    assert_eq!(p("disk_read"), "6,144 K (1,024 KB/s)", "2 MiB in 2 s");
    assert_eq!(p("disk_write"), "1,024 K (0 KB/s)");
}

#[test]
fn files_proc_refuses_read_access_denied_and_absent_ones_stay_blank() {
    let mut s = notepad();
    let denied = Reading {
        exe: Got::Denied,
        cwd: Got::Denied,
        sandbox: Got::Denied,
        rollup: Some(Got::Denied),
        io: Got::Denied,
        unit: None,
        ..reading()
    };
    s.show(Instant::now(), &denied);
    for (tab, id) in [
        (Tab::General, "exe"),
        (Tab::General, "cwd"),
        (Tab::General, "sandbox"),
        (Tab::Performance, "private"),
        (Tab::Performance, "proportional"),
        (Tab::Performance, "shared"),
        (Tab::Performance, "disk_read"),
    ] {
        assert_eq!(text(&s, tab, id), "Access denied", "{id}");
    }
    let kthread = Reading {
        exe: Got::Absent,
        rollup: Some(Got::Absent),
        status: Status::default(),
        ..reading()
    };
    s.show(Instant::now(), &kthread);
    assert_eq!(text(&s, Tab::General, "exe"), "");
    assert_eq!(text(&s, Tab::Performance, "resident"), "");
    assert_eq!(text(&s, Tab::Performance, "private"), "");
}

#[test]
fn paths_the_helper_read_show_on_one_line_with_controls_and_bidi_marks_replaced() {
    let mut s = notepad();
    let mut r = Reading { exe: Got::Denied, cwd: Got::Denied, files: Got::Denied, ..reading() };
    let facts = reprise_taskmgr_helper::proto::Facts {
        exe: Some(b"/usr/bin/evil\n\xe2\x80\xaeexe.txt".to_vec()),
        cwd: Some(b"/srv/\x1b[31mred".to_vec()),
        files: Some(reprise_taskmgr_helper::proto::Files {
            open: vec![reprise_taskmgr_helper::proto::Open {
                fd: 4,
                target: b"/var/log/a\xe2\x80\xa8b".to_vec(),
                file_type: libc::S_IFREG,
            }],
            cut: true,
        }),
        ..Default::default()
    };
    crate::elevated::with_facts(&mut r, facts, None);
    s.show(Instant::now(), &r);
    assert_eq!(text(&s, Tab::General, "exe"), "/usr/bin/evil\u{fffd}\u{fffd}exe.txt");
    assert_eq!(text(&s, Tab::General, "cwd"), "/srv/\u{fffd}[31mred");
    let Got::Value(files) = &r.files else {
        panic!("the helper's files fill the denied list");
    };
    assert_eq!(files[0].target, "/var/log/a\u{fffd}b");
    assert_eq!(files[0].kind, FdKind::File);
    assert!(r.files_cut);
}

#[test]
fn a_cut_list_of_files_ends_above_a_line_that_says_so() {
    let mut s = notepad();
    open_tab(&mut s, Tab::Files);
    s.show(Instant::now(), &Reading { files_cut: true, ..reading() });
    assert_eq!(text(&s, Tab::Files, "cut"), "Not all open files are listed.");
    let line = s.sheet.on_page(lists::CUT);
    assert!(s.list_rect().bottom() < line.y);
    open_tab(&mut s, Tab::Threads);
    assert_eq!(s.list_rect(), s.sheet.on_page(lists::LIST), "the threads are all there");
    open_tab(&mut s, Tab::Files);
    s.show(Instant::now(), &reading());
    assert_eq!(
        (text(&s, Tab::Files, "cut"), s.list_rect()),
        ("".into(), s.sheet.on_page(lists::LIST))
    );
}

#[test]
fn resident_is_the_rollups_where_it_is_readable_else_the_status() {
    let mut s = notepad();
    let r = Reading {
        rollup: Some(Got::Value(Memory { rss: 37000, pss: 30000, private: 25000, shared: 12000 })),
        ..reading()
    };
    s.show(Instant::now(), &r);
    assert_eq!(
        text(&s, Tab::Performance, "resident"),
        "37,000 K",
        "Private 25,000 K plus Shared 12,000 K"
    );
    let denied = Reading { rollup: Some(Got::Denied), ..reading() };
    s.show(Instant::now(), &denied);
    assert_eq!(text(&s, Tab::Performance, "resident"), "40,960 K");
}

#[test]
fn an_exited_process_updates_only_its_state_run_time_and_cpu() {
    let mut s = notepad();
    let row = proc(40, "notepad", 1000, 3.0, 40_960);
    let parent = proc(1, "systemd", 0, 0.0, 12_000);
    s.update(Instant::now(), &reading(), Some(&row), Some(&parent));
    let zombie = Reading {
        state: 'Z',
        run_secs: 3800,
        exe: Got::Absent,
        cwd: Got::Absent,
        argv: Vec::new(),
        sandbox: Got::Denied,
        status: Status::default(),
        rollup: Some(Got::Absent),
        io: Got::Absent,
        oom_score: None,
        ..reading()
    };
    let idle = proc(40, "notepad", 1000, 0.0, 0);
    let mut opened_on_zombie = notepad();
    opened_on_zombie.update(Instant::now(), &zombie, Some(&idle), None);
    let g = |id| text(&opened_on_zombie, Tab::General, id);
    assert_eq!(
        (g("priority"), g("unit")),
        ("20 (nice 0)".to_string(), "app-reprise-reprise\\x2dnotepad-2ax1x0.scope".to_string()),
        "a sheet opened on a zombie shows its first reading whole"
    );
    s.update(Instant::now(), &zombie, Some(&idle), None);
    let g = |id| text(&s, Tab::General, id);
    assert_eq!(g("state"), "Ended, waiting for its parent");
    assert_eq!(g("run_time"), "0:01:03:20");
    assert_eq!(g("exe"), "/usr/bin/notepad");
    assert_eq!(g("cmdline"), "/usr/bin/notepad \n--flag");
    assert_eq!(g("sandbox"), "None");
    assert_eq!(g("parent"), "systemd (1)");
    let p = |id| text(&s, Tab::Performance, id);
    assert_eq!(p("cpu"), "0%");
    assert_eq!(p("resident"), "40,960 K");
    assert_eq!(p("disk_read"), "4,096 K (0 KB/s)");

    let mut s = notepad();
    s.update(Instant::now(), &reading(), Some(&row), Some(&parent));
    let exiting = Reading {
        state: 'R',
        argv: Vec::new(),
        status: Status::default(),
        rollup: Some(Got::Absent),
        ..reading()
    };
    s.update(Instant::now(), &exiting, Some(&row), Some(&parent));
    assert_eq!(
        text(&s, Tab::Performance, "resident"),
        "40,960 K",
        "its memory gone before it turned zombie"
    );
    assert_eq!(text(&s, Tab::General, "state"), "Running");
    assert_eq!(state_text('X'), "Ended");
    assert_eq!(state_text('P'), "Idle");
}

#[test]
fn a_command_line_argument_is_quoted_where_a_shell_would_split_it() {
    assert_eq!(shell_word("/usr/bin/foot"), "/usr/bin/foot");
    assert_eq!(shell_word("--name=a,b"), "--name=a,b");
    assert_eq!(shell_word("a b"), "'a b'");
    assert_eq!(shell_word(""), "''");
    assert_eq!(shell_word("it's"), r"'it'\''s'");
    assert_eq!(shell_word("a\nb's"), r"$'a\nb\'s'");
    let mut s = notepad();
    let r = Reading { argv: vec!["sh".into(), "-c".into(), "echo a; ls".into()], ..reading() };
    s.show(Instant::now(), &r);
    assert_eq!(text(&s, Tab::General, "cmdline"), "sh \n-c \n'echo a; ls'");
}

#[test]
fn a_role_shows_after_the_name_in_the_name_row_title_and_parent_link() {
    let row = crate::sample::ProcRow {
        role: Some(crate::roles::Role::Renderer),
        ..proc(40, "brave", 1000, 3.0, 40_960)
    };
    let mut s = Sheet::new(repriseapp::window_id(1), &row);
    assert_eq!(text(&s, Tab::General, "name"), "brave: renderer");
    assert_eq!(s.title(), "brave: renderer (40) Details");
    let zygote = crate::sample::ProcRow {
        role: Some(crate::roles::Role::Zygote),
        ..proc(30, "brave", 1000, 0.0, 9_000)
    };
    s.show_row(&row, Some(&zygote));
    assert_eq!(text(&s, Tab::General, "parent"), "brave: zygote (30)");
}

#[test]
fn an_ended_process_keeps_its_last_values_and_says_so() {
    let mut s = notepad();
    s.show(Instant::now(), &reading());
    assert_eq!(s.title(), "notepad (40) Details");
    s.end();
    assert_eq!(s.title(), "notepad (40) Details (Ended)");
    assert_eq!(text(&s, Tab::General, "state"), "Ended");
    assert_eq!(text(&s, Tab::Performance, "resident"), "40,960 K");
}

#[test]
fn the_parent_link_opens_the_parent_and_close_closes() {
    let mut s = notepad();
    let link = propsheet::Event::Page(0, form::Event::Pressed(PARENT));
    assert_eq!(s.event(link), Outcome::OpenParent((1, 101)));
    assert_eq!(s.event(propsheet::Event::Cancel), Outcome::Close);
    let mut row = proc(40, "notepad", 1000, 3.0, 40_960);
    s.show_row(&row, None);
    assert_eq!(s.event(link), Outcome::Redraw, "no parent listed: nothing opens");
    assert_eq!(text(&s, Tab::General, PARENT), "1", "its PID");
    row.ppid = 0;
    s.show_row(&row, None);
    assert_eq!(text(&s, Tab::General, PARENT), "None");
}

fn alt_enter() -> Event {
    Event::Key(KeyInput { sym: keysym::RETURN, utf8: None, mods: Mods::ALT, edit: None })
}

#[test]
fn a_list_on_a_page_cut_short_draws_and_takes_the_pointer_on_the_page_only() {
    let ctx = ctx();
    let px = ctx.forms().fonts.size_px;
    let mut s = notepad();
    let threads = (0..40).map(|i| thread(40 + i, "worker", 'S', 1000)).collect();
    s.show(Instant::now(), &Reading { threads: Got::Value(threads), ..reading() });
    open_tab(&mut s, Tab::Threads);
    s.sheet.fit((s.sheet.size.0, 300));
    let clip = s.sheet.page_clip(&ctx.text, px).expect("the page scrolls");
    let r = s.list_rect();
    assert!(r.bottom() > clip.bottom() + 40, "the list runs past the page");

    let mut c = Canvas::new(s.sheet.size.0 as u32, r.bottom() as u32);
    s.draw_list(&mut c, &ctx, &ctx.forms().paint(), px);
    let drawn = |y: i32| (r.x..r.right()).any(|x| c.get(x, y) != 0);
    assert!(drawn(clip.bottom() - 1) && !(clip.bottom()..r.bottom()).any(drawn));

    let mut wheel = |y| {
        let ev = PointerInput::Scroll { x: r.x + 20, y, rows: 1 };
        s.list_input(&Event::Pointer(ev), &ctx)
    };
    assert_eq!(wheel(clip.bottom() + 10), Took::Pass { redraw: false }, "over Close");
    assert_eq!(wheel(clip.bottom() - 10), Took::Taken { redraw: true });

    let list = s.lists.list_mut(Tab::Threads);
    list.view.top = 9;
    let sb = list.layout(r, &ctx).scrollbar.expect("40 threads overflow the list");
    let mods = Mods::default();
    let press = PointerInput::Press {
        x: sb.x + 5,
        y: sb.y + 3,
        button: repriseapp::BTN_LEFT,
        time: 0,
        mods,
    };
    s.list_input(&Event::Pointer(press), &ctx);
    reprisebus::testbus::until("the held arrow repeats", || {
        s.list_input(&Event::Tick, &ctx);
        s.lists.list_mut(Tab::Threads).view.top == 7
    });
}

#[test]
fn details_opens_once_per_process_and_reads_it_until_it_ends() {
    let (mut ctx, mut t) = loaded(ctx());
    let (tx, cmds) = std::sync::mpsc::channel();
    let (_out, rx) = std::sync::mpsc::channel();
    t.worker = Some(worker::Handle { tx, rx });
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 0);
    let p = t.selected_proc().unwrap().clone();
    let labels: Vec<String> = (t.proc_menu().unwrap().iter())
        .filter_map(|(item, _)| match item {
            reprisekit::controls::menu::MenuItem::Entry { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(&labels[labels.len() - 2..], ["Details...", "Properties"]);
    sent(&cmds);

    t.event(MAIN, alt_enter(), &mut ctx);
    assert_eq!(t.details.len(), 1);
    let win = t.details[0].win;
    let got = sent(&cmds);
    assert!(
        got.contains(&Sent::Watch(vec![Watch {
            key: (p.pid, p.start),
            sockets: false,
            memory: true
        }])),
        "{got:?}"
    );
    assert!(got.contains(&Sent::Gpu(true)), "GPU read while a sheet is open");
    assert!(got.contains(&Sent::Now));
    let kids = t.children(&ctx);
    let kid = kids.iter().find(|c| c.id == win).expect("a window");
    assert_eq!(kid.title, format!("{} ({}) Details", p.name, p.pid));
    assert!(!kid.modal);

    let again = t.event(MAIN, alt_enter(), &mut ctx);
    assert_eq!((t.details.len(), again.raise), (1, Some(win)), "raised, not opened twice");
    sent(&cmds);

    let ctrl_tab = |shift| {
        Event::Key(KeyInput::pressed(
            keysym::TAB,
            None,
            Mods { ctrl: true, shift, ..Mods::default() },
        ))
    };
    t.event(win, ctrl_tab(true), &mut ctx);
    assert_eq!(t.details[0].list_tab(), Some(Tab::Files));
    let got = sent(&cmds);
    let watch =
        |sockets, memory| Sent::Watch(vec![Watch { key: (p.pid, p.start), sockets, memory }]);
    assert!(got.contains(&watch(true, true)), "sockets read for Files and network: {got:?}");
    assert!(got.contains(&Sent::Now));

    let mut snap = crate::tests::snapshot();
    snap.details.insert((p.pid, p.start), Some(reading()));
    t.take(snap, &mut ctx);
    assert_eq!(text(&t.details[0], Tab::General, "state"), "Sleeping");
    let got = sent(&cmds);
    assert!(got.contains(&watch(true, false)), "memory only for the first reading: {got:?}");
    let private = text(&t.details[0], Tab::Performance, "private").to_string();
    let mut snap = crate::tests::snapshot();
    snap.details.insert((p.pid, p.start), Some(Reading { rollup: None, ..reading() }));
    t.take(snap, &mut ctx);
    assert_eq!(text(&t.details[0], Tab::Performance, "private"), private, "kept while not read");
    open_tab(&mut t.details[0], Tab::General);
    t.event(win, ctrl_tab(false), &mut ctx);
    let got = sent(&cmds);
    assert!(got.contains(&watch(false, true)), "read for Performance: {got:?}");
    assert!(got.contains(&Sent::Now));
    let mut snap = crate::tests::snapshot();
    snap.details.insert((p.pid, p.start), None);
    t.take(snap, &mut ctx);
    assert!(t.details[0].ended);
    assert!(sent(&cmds).contains(&Sent::Watch(vec![])), "an ended process is read no more");

    t.event(win, Event::CloseRequest, &mut ctx);
    assert!(t.details.is_empty());
}

#[test]
fn a_sheet_with_no_reading_follows_its_list_row_and_ends_when_it_leaves_the_list() {
    let (mut ctx, mut t) = loaded(ctx());
    open(&mut t, &mut ctx, Page::Processes);
    click_row(&mut t, &mut ctx, 0);
    let p = t.selected_proc().unwrap().clone();
    t.event(MAIN, alt_enter(), &mut ctx);
    let mut snap = crate::tests::snapshot();
    let row = (snap.procs.iter_mut()).find(|r| r.pid == p.pid).unwrap();
    row.cpu = 42.0;
    t.take(snap, &mut ctx);
    assert_eq!(text(&t.details[0], Tab::Performance, "cpu"), "42%");
    assert!(!t.details[0].ended);
    let mut snap = crate::tests::snapshot();
    snap.procs.clear();
    t.take(snap, &mut ctx);
    assert!(!t.details[0].ended, "an empty list is a failed read of /proc, not every process gone");
    let mut snap = crate::tests::snapshot();
    snap.procs.retain(|r| r.pid != p.pid);
    t.take(snap, &mut ctx);
    assert!(t.details[0].ended, "its process left the list");
    assert_eq!(text(&t.details[0], Tab::General, "state"), "Ended");
}

#[test]
fn alt_enter_on_a_program_opens_its_process() {
    let (mut ctx, mut t) = loaded(ctx());
    open(&mut t, &mut ctx, Page::Applications);
    click_row(&mut t, &mut ctx, 0);
    let first = t.selected_app().expect("a program row").procs[0].at;
    let p = t.snap.procs[first].clone();
    t.event(MAIN, alt_enter(), &mut ctx);
    assert_eq!(t.details.len(), 1);
    assert_eq!(t.details[0].key, (p.pid, p.start));
    let win = t.details[0].win;
    repriseapp::check_bar_room_for_tests(&mut t, win, &mut ctx);
}

#[test]
fn the_details_sheet_is_pinned_in_every_interface_at_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let (mut ctx, mut t) = loaded(themed_ctx(reprisekit::interfaces::theme_for(i)));
        let mut s = notepad();
        s.show(Instant::now(), &reading());
        s.page(Tab::General).set_text("started", "12/5/2026 9:00:00 AM");
        let win = s.win;
        t.details.push(s);
        let size = ctx.forms().text.size(CLIENT);
        for (k, tab) in Tab::ALL.iter().enumerate() {
            t.details[0].sheet.tabs.open = k;
            t.details[0].sync_lists();
            for d in [1, 2] {
                let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, d);
                ctx.at_scale(d, |ctx| t.draw(win, &mut c, ctx));
                got.push((format!("{i:?} {tab:?} @{d}"), fnv(&c)));
            }
        }
    }
    reprisekit::check_pins!("details", &got);
}

#[test]
fn threads_show_their_share_of_the_machine_since_the_last_reading() {
    let mut s = notepad();
    open_tab(&mut s, Tab::Threads);
    let now = Instant::now();
    s.show(now, &reading());
    assert_eq!(column(&s, Tab::Threads, 1), ["40", "41", "43"], "by TID");
    assert_eq!(column(&s, Tab::Threads, 2), ["0%", "0%", "0%"], "no share before a second reading");
    assert_eq!(column(&s, Tab::Threads, 0)[2], "Render Thread");
    assert_eq!(column(&s, Tab::Threads, 3), ["Sleeping", "Sleeping", "Running"]);

    let mut later = reading();
    later.threads = Got::Value(vec![
        thread(40, "notepad", 'S', 1040),
        thread(43, "Render Thread", 'R', 5100),
        thread(44, "pool", 'S', 10),
    ]);
    later.cpu_total = 10_400;
    s.show(now + Duration::from_secs(1), &later);
    assert_eq!(column(&s, Tab::Threads, 1), ["40", "43", "44"], "41 ended, 44 began");
    assert_eq!(
        column(&s, Tab::Threads, 2),
        ["10%", "25%", "0%"],
        "40 and 100 of the machine's 400 ticks"
    );
}

#[test]
fn a_title_click_sorts_a_list_and_the_selected_row_stays_selected() {
    let mut s = notepad();
    open_tab(&mut s, Tab::Threads);
    s.show(Instant::now(), &reading());
    s.lists.threads.list.view.selection.set_only(Some(0));
    s.lists.sort_by(Tab::Threads, 2);
    assert_eq!(s.lists.threads.list.view.sort, Some((2, false)), "the busiest first");
    s.lists.sort_by(Tab::Threads, 0);
    s.lists.sort_by(Tab::Threads, 0);
    assert_eq!(s.lists.threads.list.view.sort, Some((0, false)), "a second click turns it");
    assert_eq!(column(&s, Tab::Threads, 0), ["Render Thread", "notepad", "gmain"]);
    assert_eq!(
        s.lists.threads.list.selected(),
        Some(1),
        "notepad (40) stays picked where it moved"
    );
    s.show(Instant::now(), &reading());
    assert_eq!(s.lists.threads.list.selected(), Some(1), "through a reading");
}

#[test]
fn open_files_list_by_number_with_their_kind_and_what_they_refer_to() {
    let mut s = notepad();
    open_tab(&mut s, Tab::Files);
    s.show(Instant::now(), &reading());
    assert_eq!(column(&s, Tab::Files, 0), ["0", "3", "5", "9"]);
    assert_eq!(column(&s, Tab::Files, 1), ["Device", "File", "Socket", "Other"]);
    assert_eq!(
        column(&s, Tab::Files, 2),
        [
            "/dev/null",
            "/home/u/notes.txt",
            "TCP 192.168.1.20:43210->93.184.216.34:443 (Established)",
            "anon_inode:[eventfd]"
        ]
    );
}

#[test]
fn a_reading_without_the_socket_list_keeps_the_sockets_last_shown() {
    let mut s = notepad();
    open_tab(&mut s, Tab::Files);
    let now = Instant::now();
    s.show(now, &reading());
    open_tab(&mut s, Tab::General);
    let mut hidden = reading();
    if let Got::Value(files) = &mut hidden.files {
        files.iter_mut().for_each(|f| f.socket = None);
    }
    s.show(now, &hidden);
    s.show(now, &hidden);
    open_tab(&mut s, Tab::Files);
    assert_eq!(
        column(&s, Tab::Files, 2)[2],
        "TCP 192.168.1.20:43210->93.184.216.34:443 (Established)"
    );
}

#[test]
fn a_socket_reads_as_its_protocol_addresses_and_state_and_another_as_its_inode() {
    let text = |s: Option<Socket>, target: &str| {
        lists::file_text(&OpenFile { socket: s, ..file(5, FdKind::Socket, target) })
    };
    let listening =
        Socket { state: State::Listen, ..socket(Proto::Tcp, "0.0.0.0:8000", "0.0.0.0:0") };
    assert_eq!(text(Some(listening), "socket:[48211]"), "TCP 0.0.0.0:8000 (Listening)");
    assert_eq!(
        text(Some(socket(Proto::Tcp, "[::1]:8000", "[::1]:51000")), "socket:[48211]"),
        "TCP [::1]:8000->[::1]:51000 (Established)"
    );
    assert_eq!(
        text(Some(socket(Proto::Udp, "0.0.0.0:5353", "0.0.0.0:0")), "socket:[48211]"),
        "UDP 0.0.0.0:5353"
    );
    assert_eq!(
        text(Some(socket(Proto::Udp, "10.0.0.2:40000", "1.1.1.1:53")), "socket:[48211]"),
        "UDP 10.0.0.2:40000->1.1.1.1:53"
    );
    assert_eq!(text(None, "socket:[48212]"), "Socket 48212", "a local socket");
    assert_eq!(
        text(None, "/run/user/1000/bus"),
        "/run/user/1000/bus",
        "a socket file opened by path"
    );
}

#[test]
fn descriptors_proc_refuses_read_access_denied_in_the_empty_list() {
    let mut s = notepad();
    let denied = Reading { files: Got::Denied, ..reading() };
    open_tab(&mut s, Tab::Files);
    s.show(Instant::now(), &denied);
    let files = &s.lists.files.list.view;
    assert!(files.rows.is_empty());
    assert_eq!(files.note.as_deref(), Some("Access denied"));
    open_tab(&mut s, Tab::Threads);
    assert_eq!(s.lists.threads.list.view.note, None);
    open_tab(&mut s, Tab::Files);
    s.show(Instant::now(), &reading());
    assert_eq!(s.lists.files.list.view.note, None);
}

fn key(sym: u32, shift: bool) -> Event {
    Event::Key(KeyInput { sym, utf8: None, mods: Mods { shift, ..Mods::default() }, edit: None })
}

#[test]
fn the_list_is_the_tab_stop_between_the_strip_and_close_and_takes_the_arrows() {
    let ctx = ctx();
    let mut s = notepad();
    open_tab(&mut s, Tab::Threads);
    s.show(Instant::now(), &reading());
    s.sheet.blur();
    s.sheet.tabs.focused = true;
    let taken = Took::Taken { redraw: true };
    assert_eq!(s.list_input(&key(keysym::TAB, false), &ctx), taken);
    assert!(s.lists.focused && !s.sheet.tabs.focused);
    s.show(Instant::now(), &reading());
    assert_eq!(
        s.lists.threads.list.view.selection.focus,
        Some(0),
        "a reading keeps the caret with nothing picked"
    );
    s.list_input(&key(keysym::DOWN, false), &ctx);
    assert_eq!(s.lists.threads.list.selected(), Some(1), "Down from the first row");
    assert_eq!(s.list_input(&key(keysym::TAB, false), &ctx), taken);
    assert!(!s.lists.focused);
    assert_eq!(s.sheet.open().focus(), s.sheet.open().index_of(form::OK), "Close");
    assert_eq!(s.list_input(&key(keysym::TAB, true), &ctx), taken, "Shift+Tab back");
    assert!(s.lists.focused);
    let close = s.sheet.open().rect(form::OK).expect("Close");
    assert!(s.reader(Reader::Focus((close.x + 4, close.y + 4)), &ctx), "a reader's Focus");
    assert!(!s.lists.focused);
    s.list_input(&key(keysym::TAB, true), &ctx);
    s.list_input(&key(keysym::TAB, true), &ctx);
    assert!(s.sheet.tabs.focused && !s.lists.focused, "on to the strip");

    let r = s.list_rect();
    let last = Reader::Reveal { at: (r.x, r.y), row: 99, node: Rect::default(), view: false };
    let list = &mut s.lists.threads.list;
    list.view.rows = vec![list.view.rows[0].clone(); 100];
    assert!(s.reader(last, &ctx), "a thread out of view");
}

#[test]
fn a_press_in_the_list_picks_a_row_and_a_title_release_sorts() {
    let ctx = ctx();
    let mut s = notepad();
    open_tab(&mut s, Tab::Files);
    s.show(Instant::now(), &reading());
    let lay = s.lists.files.list.layout(s.sheet.on_page(lists::LIST), &ctx);
    let row = lay.body;
    let (x, y) = (row.x + 10, row.y + lay.row_h() + 2);
    let press = |x, y| {
        Event::Pointer(PointerInput::Press {
            x,
            y,
            button: repriseapp::BTN_LEFT,
            time: 0,
            mods: Mods::default(),
        })
    };
    let release = |x, y| {
        Event::Pointer(PointerInput::Release {
            x,
            y,
            button: repriseapp::BTN_LEFT,
            mods: Mods::default(),
        })
    };
    s.list_input(&press(x, y), &ctx);
    assert_eq!(s.lists.files.list.selected(), Some(1), "fd 3");
    assert!(s.lists.focused);
    s.list_input(&release(x, y), &ctx);
    let (hx, hy) = (lay.header.x + 5, lay.header.y + 3);
    s.list_input(&press(hx, hy), &ctx);
    s.list_input(&release(hx, hy), &ctx);
    assert_eq!(s.lists.files.list.view.sort, Some((0, false)), "FD the other way");
    assert_eq!(column(&s, Tab::Files, 0), ["9", "5", "3", "0"]);
    assert_eq!(s.lists.files.list.selected(), Some(2), "fd 3 kept");
}

#[test]
fn the_pages_of_a_process_fit_their_text_in_every_look() {
    let over = reprisekit::interfaces::form_overflows(|_, _, _| {
        let names = ["General", "Performance"].map(String::from);
        names.into_iter().zip(notepad().sheet.pages).collect()
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

#[test]
fn every_list_title_fits_its_header_with_the_sort_arrow() {
    let over = reprisekit::interfaces::overflows(|_, theme, text| {
        let p = theme.paint();
        let lists = lists::Lists::new();
        let mut over = Vec::new();
        for list in [&lists.threads.list, &lists.files.list] {
            for col in 0..list.view.columns.len() {
                let mut view = list.view.clone();
                view.sort = Some((col, true));
                let r = reprisekit::raster::Rect::new(0, 0, 331, 364);
                let lay = reprisekit::controls::listview::layout(&view, r, &theme.controls());
                let px = theme.fonts.size_px;
                for (ci, by) in
                    reprisekit::controls::listview::header_overflows(&view, &lay, text, &p, px)
                {
                    over.push((view.columns[ci].title.clone(), "header", by));
                }
            }
        }
        over
    });
    assert!(over.is_empty(), "{}", over.join("\n"));
}

#[test]
fn a_reused_descriptor_number_drops_the_pick_and_the_caret_stays_on_its_row() {
    let mut s = notepad();
    open_tab(&mut s, Tab::Files);
    s.show(Instant::now(), &reading());
    s.lists.files.list.view.selection.set_only(Some(1));
    let mut later = reading();
    later.files = Got::Value(vec![
        file(0, FdKind::Device, "/dev/null"),
        file(3, FdKind::File, "/home/u/other.txt"),
    ]);
    s.show(Instant::now(), &later);
    let sel = &s.lists.files.list.view.selection;
    assert_eq!(s.lists.files.list.selected(), None, "fd 3 is another file now");
    assert_eq!(sel.focus, Some(1), "the caret stays on fd 3's row");
}

#[test]
fn a_hidden_list_is_filled_when_its_tab_opens() {
    let mut s = notepad();
    s.show(Instant::now(), &reading());
    assert!(s.lists.threads.list.view.rows.is_empty());
    open_tab(&mut s, Tab::Threads);
    assert_eq!(column(&s, Tab::Threads, 1), ["40", "41", "43"]);
}

#[test]
fn every_control_on_every_tab_of_the_sheet_has_a_name() {
    let (ctx, mut t) = loaded(ctx());
    let mut s = notepad();
    s.show(Instant::now(), &reading());
    let win = s.win;
    t.details.push(s);
    let mut found = Vec::new();
    for (k, tab) in Tab::ALL.iter().enumerate() {
        t.details[0].sheet.tabs.open = k;
        t.details[0].sync_lists();
        let mut tree = reprisekit::access::Tree::window("Properties", ctx.size);
        repriseapp::Extended::access(&mut t, win, &mut tree, &ctx);
        assert!(tree.pushed() > 1, "{tab:?} pushes its controls");
        found.extend(tree.unnamed().into_iter().map(|n| format!("{tab:?}: {n}")));
    }
    assert_eq!(found, Vec::<String>::new());
}

#[test]
fn a_program_menu_opens_details_on_its_process_and_greys_without_one() {
    use reprisekit::controls::menu::MenuItem;
    let details_live = |t: &TaskMgr| {
        let rows = t.app_menu().expect("a menu");
        let (item, act) = rows.last().expect("rows").clone();
        let label = match item {
            MenuItem::Entry { label, .. } => label,
            _ => String::new(),
        };
        (label, act)
    };
    let (mut ctx, mut t) = loaded(ctx());
    open(&mut t, &mut ctx, Page::Applications);
    click_row(&mut t, &mut ctx, 0);
    let pid = {
        let r = t.selected_app().expect("a program row");
        t.process_of(r).expect("a listed process")
    };
    assert_eq!(details_live(&t), ("Details...".into(), Some(Act::Details)));
    t.act(Act::Details, &mut ctx);
    assert_eq!(t.details.len(), 1);
    assert_eq!(t.details[0].key.0, pid);

    t.details.clear();
    for i in 0..4 {
        click_row(&mut t, &mut ctx, i);
        if (t.selected_app())
            .is_some_and(|r| r.unit.as_deref().is_some_and(|u| u.contains("mystery")))
        {
            break;
        }
    }
    assert_eq!(details_live(&t), ("Details...".into(), None), "its process is not listed");
    t.act(Act::Details, &mut ctx);
    assert!(t.details.is_empty());
}
