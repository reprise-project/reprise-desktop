use super::read::{Rollup, Status};
use super::*;
use crate::tests::{Sent, click_row, ctx, fnv, loaded, open, pins, proc, sent, themed_ctx};
use crate::{Page, worker};
use repriseapp::{App, Event, KeyInput, MAIN, Mods};
use reprisekit::interface::Interface;
use reprisekit::raster::Canvas;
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
        status: Status {
            rss: Some(40960),
            peak: Some(50000),
            swap: Some(0),
            nested: false,
        },
        rollup: Got::Value(Rollup {
            rss: 40960,
            pss: 30000,
            private: 25000,
            shared: 12000,
        }),
        io: Got::Value(IoBytes {
            read: 4 << 20,
            write: 1 << 20,
        }),
        oom_score: Some(667),
    }
}

/// What row `id` of tab `tab` shows: a label's or link's text, a field's or memo's.
fn text(s: &Sheet, tab: Tab, id: &str) -> String {
    let i = Tab::ALL.iter().position(|t| *t == tab).unwrap();
    match s.sheet.pages[i].item(id).map(|it| &it.control) {
        Some(Control::Label { text, .. }) => text.clone(),
        Some(Control::Link { label, .. }) => label.clone(),
        Some(Control::Edit { edit, .. }) => edit.text.clone(),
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
    assert_eq!(
        g("cmdline"),
        "/usr/bin/notepad \n--flag",
        "an argument a row"
    );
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
    assert_eq!(
        p("disk_read"),
        "4,096 K (0 KB/s)",
        "no rate before a second reading"
    );
    assert_eq!(p("oom"), "667");

    let mut later = reading();
    later.io = Got::Value(IoBytes {
        read: 6 << 20,
        write: 1 << 20,
    });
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
        rollup: Got::Denied,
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
        rollup: Got::Absent,
        status: Status::default(),
        ..reading()
    };
    s.show(Instant::now(), &kthread);
    assert_eq!(text(&s, Tab::General, "exe"), "");
    assert_eq!(text(&s, Tab::Performance, "resident"), "");
    assert_eq!(text(&s, Tab::Performance, "private"), "");
}

#[test]
fn resident_is_the_rollups_where_it_is_readable_else_the_status() {
    let mut s = notepad();
    let r = Reading {
        rollup: Got::Value(Rollup {
            rss: 37000,
            pss: 30000,
            private: 25000,
            shared: 12000,
        }),
        ..reading()
    };
    s.show(Instant::now(), &r);
    assert_eq!(
        text(&s, Tab::Performance, "resident"),
        "37,000 K",
        "Private 25,000 K plus Shared 12,000 K"
    );
    let denied = Reading {
        rollup: Got::Denied,
        ..reading()
    };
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
        rollup: Got::Absent,
        io: Got::Absent,
        oom_score: None,
        ..reading()
    };
    let idle = proc(40, "notepad", 1000, 0.0, 0);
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
        rollup: Got::Absent,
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
    let r = Reading {
        argv: vec!["sh".into(), "-c".into(), "echo a; ls".into()],
        ..reading()
    };
    s.show(Instant::now(), &r);
    assert_eq!(text(&s, Tab::General, "cmdline"), "sh \n-c \n'echo a; ls'");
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
    assert_eq!(
        s.event(link),
        Outcome::Redraw,
        "no parent listed: nothing opens"
    );
    assert_eq!(text(&s, Tab::General, PARENT), "1", "its PID");
    row.ppid = 0;
    s.show_row(&row, None);
    assert_eq!(text(&s, Tab::General, PARENT), "None");
}

fn alt_enter() -> Event {
    Event::Key(KeyInput {
        sym: keysym::RETURN,
        utf8: None,
        mods: Mods {
            alt: true,
            ..Mods::default()
        },
        edit: None,
    })
}

#[test]
fn details_opens_once_per_process_and_reads_it_until_it_ends() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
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
        got.contains(&Sent::Watch(vec![(p.pid, p.start)])),
        "{got:?}"
    );
    assert!(
        got.contains(&Sent::Gpu(true)),
        "GPU read while a sheet is open"
    );
    assert!(got.contains(&Sent::Now), "read at once");
    let kids = t.children();
    let kid = kids.iter().find(|c| c.id == win).expect("a window");
    assert_eq!(kid.title, format!("{} ({}) Details", p.name, p.pid));
    assert!(!kid.modal);

    let again = t.event(MAIN, alt_enter(), &mut ctx);
    assert_eq!(
        (t.details.len(), again.raise),
        (1, Some(win)),
        "raised, not opened twice"
    );

    let mut snap = crate::tests::snapshot();
    snap.details.insert((p.pid, p.start), Some(reading()));
    t.take(snap, &mut ctx);
    assert_eq!(text(&t.details[0], Tab::General, "state"), "Sleeping");
    let mut snap = crate::tests::snapshot();
    snap.details.insert((p.pid, p.start), None);
    t.take(snap, &mut ctx);
    assert!(t.details[0].ended);
    assert!(
        sent(&cmds).contains(&Sent::Watch(vec![])),
        "an ended process is read no more"
    );

    t.event(win, Event::CloseRequest, &mut ctx);
    assert!(t.details.is_empty());
}

#[test]
fn alt_enter_on_a_program_opens_its_first_process() {
    let mut ctx = ctx();
    let mut t = loaded(&mut ctx);
    open(&mut t, &mut ctx, Page::Applications);
    click_row(&mut t, &mut ctx, 0);
    let first = t.selected_app().expect("a program row").procs[0].at;
    let p = t.snap.procs[first].clone();
    t.event(MAIN, alt_enter(), &mut ctx);
    assert_eq!(t.details.len(), 1);
    assert_eq!(t.details[0].key, (p.pid, p.start));
}

#[test]
fn the_details_sheet_is_pinned_in_every_interface_at_1_and_2() {
    reprisekit::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let mut ctx = themed_ctx(reprisekit::interfaces::theme_for(i));
        let mut t = loaded(&mut ctx);
        let mut s = notepad();
        s.show(Instant::now(), &reading());
        s.page(Tab::General)
            .set_text("started", "12/5/2026 9:00:00 AM");
        let win = s.win;
        t.details.push(s);
        let size = ctx.forms().text.size(CLIENT);
        for (k, tab) in Tab::ALL.iter().enumerate() {
            t.details[0].sheet.tabs.open = k;
            for d in [1, 2] {
                let mut c = Canvas::with_scale(size.0 as u32, size.1 as u32, d);
                ctx.at_scale(d, |ctx| t.draw(win, &mut c, ctx));
                got.push((format!("{i:?} {tab:?} @{d}"), fnv(&c)));
            }
        }
    }
    pins("details", &got);
}
