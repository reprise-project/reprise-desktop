use super::*;

const UID: u32 = 1000;

fn p(pid: i32, ppid: i32, name: &str, uid: u32, cpu: f64) -> ProcRow {
    ProcRow {
        pid,
        ppid,
        start: 100 + pid as u64,
        name: name.into(),
        uid,
        cpu,
        mem_kb: 1_000,
        ..Default::default()
    }
}

fn window(id: u64, app_id: &str, pid: u32) -> AppWindow {
    AppWindow {
        id,
        app_id: app_id.into(),
        pid,
        title: app_id.into(),
        button: true,
        owner: 0,
        icon: String::new(),
    }
}

fn scope(unit: &str, app: &str, pids: &[i32]) -> Scope {
    Scope {
        unit: unit.into(),
        app: AppId::new(app).unwrap(),
        pids: pids.to_vec(),
    }
}

/// The user's manager, an editor in a scope with a helper under it, a terminal outside every
/// scope with a shell under it, two services and root's daemon.
fn procs() -> Vec<ProcRow> {
    vec![
        p(1, 0, "systemd", 0, 0.0),
        p(5, 1, "daemon", 0, 0.0),
        p(10, 1, "systemd", UID, 0.0),
        p(11, 10, "pipewire", UID, 1.0),
        p(12, 10, "dbus-broker", UID, 0.0),
        p(13, 12, "dbus-broker-launch", UID, 0.0),
        p(20, 1, "reprise", UID, 3.0),
        p(30, 20, "notepad", UID, 4.0),
        p(31, 30, "spell", UID, 2.0),
        p(40, 20, "foot", UID, 1.0),
        p(41, 40, "bash", UID, 0.0),
    ]
}

fn forest_of(procs: &[ProcRow], windows: Option<&[AppWindow]>) -> Forest {
    let scopes = [scope(
        "app-reprise-notepad-1.scope",
        "reprise.notepad",
        &[30, 31],
    )];
    build(&Session {
        procs,
        uid: UID,
        scopes: &scopes,
        windows,
        sandboxed: &HashSet::new(),
        entries: &[],
        hung: &[],
    })
}

fn names(rows: &[Proc], procs: &[ProcRow]) -> Vec<String> {
    let mut out = Vec::new();
    for r in rows {
        let kids = names(&r.kids, procs);
        out.push(match kids.is_empty() {
            true => procs[r.at].name.clone(),
            false => format!("{}[{}]", procs[r.at].name, kids.join(" ")),
        });
    }
    out
}

#[test]
fn a_scope_and_a_lone_windows_app_id_are_programs_holding_their_process_trees() {
    let procs = procs();
    let windows = [window(1, "reprise.notepad", 30), window(2, "foot", 40)];
    let f = forest_of(&procs, Some(&windows));
    let progs: Vec<(&ProgramKey, Vec<String>)> = (f.programs.iter())
        .map(|g| (&g.key, names(&g.procs, &procs)))
        .collect();
    assert_eq!(
        progs,
        [
            (
                &ProgramKey::Scope("app-reprise-notepad-1.scope".into()),
                vec!["notepad[spell]".to_string()]
            ),
            (
                &ProgramKey::App("foot".into()),
                vec!["foot[bash]".to_string()]
            ),
        ]
    );
    assert_eq!(f.programs[0].windows.len(), 1);
    assert_eq!(
        names(&f.others, &procs),
        [
            "systemd",
            "pipewire",
            "dbus-broker[dbus-broker-launch]",
            "reprise"
        ],
        "the user's manager adopts nothing and root's processes are left out"
    );
    assert_eq!(count(&f), 9);
}

#[test]
fn without_the_compositors_windows_each_scope_is_a_program_and_the_rest_are_processes() {
    let procs = procs();
    let f = forest_of(&procs, None);
    assert_eq!(f.programs.len(), 1);
    assert!(names(&f.others, &procs).contains(&"reprise[foot[bash]]".to_string()));
}

#[test]
fn two_windows_of_one_app_id_outside_every_scope_are_one_program() {
    let procs = procs();
    let windows = [window(2, "foot", 40), window(3, "foot", 40)];
    let f = forest_of(&procs, Some(&windows));
    let foot = &f.programs[1];
    assert_eq!((foot.name.as_str(), foot.windows.len()), ("foot", 2));
}

fn shown(lines: &[Line]) -> Vec<String> {
    (lines.iter())
        .map(|l| format!("{}{}", "  ".repeat(l.depth), l.name))
        .collect()
}

#[test]
fn rows_start_closed_and_an_open_branch_shows_its_children_sorted_under_it() {
    let procs = procs();
    let windows = [window(1, "reprise.notepad", 30), window(2, "foot", 40)];
    let f = forest_of(&procs, Some(&windows));
    let (lines, at) = lines(
        &f,
        &procs,
        &HashSet::new(),
        (Col::Name, true),
        false,
        &mut HashSet::new(),
    );
    assert_eq!(
        shown(&lines[..at.others]),
        ["foot", "reprise.notepad"],
        "programs by name, closed"
    );
    assert_eq!(lines[0].open, Some(false));
    let open = HashSet::from([
        NodeKey::Program(ProgramKey::Scope("app-reprise-notepad-1.scope".into())),
        NodeKey::Process(30, 130),
        NodeKey::Process(12, 112),
    ]);
    let (lines, at) = super::lines(
        &f,
        &procs,
        &open,
        (Col::Cpu, false),
        false,
        &mut HashSet::new(),
    );
    assert_eq!(
        shown(&lines),
        [
            "reprise.notepad",
            "  notepad: reprise.notepad",
            "    spell",
            "foot",
            "reprise",
            "pipewire",
            "dbus-broker",
            "  dbus-broker-launch",
            "systemd",
        ],
        "the busiest first at each level, children kept under their parents"
    );
    assert_eq!(
        at,
        Sections {
            background: 4,
            reprise: 4,
            others: 4
        }
    );
    assert_eq!(lines[0].sums.cpu, 6.0, "a program sums its processes");
    assert_eq!(lines[0].cell(Col::Pid), "");
    assert_eq!(lines[1].cell(Col::Pid), "30");
}

#[test]
fn same_named_programs_show_their_window_titles_and_a_process_its_windows_over_its_hint() {
    let mut procs = procs();
    for (pid, hint) in [(50, "b.txt"), (51, "c.txt")] {
        procs.push(ProcRow {
            hint: Some(hint.into()),
            ..p(pid, 20, "notepad", UID, 0.0)
        });
    }
    let titled = |id, pid, title: &str| AppWindow {
        title: title.into(),
        ..window(id, "reprise.notepad", pid)
    };
    let windows = [
        titled(1, 30, "a.txt - Notepad"),
        titled(2, 50, "b.txt - Notepad"),
        titled(3, 51, "c.txt - Notepad"),
        window(4, "foot", 40),
    ];
    let scopes = [
        scope("app-reprise-notepad-1.scope", "reprise.notepad", &[30, 31]),
        scope("app-reprise-notepad-2.scope", "reprise.notepad", &[50, 51]),
    ];
    let f = build(&Session {
        procs: &procs,
        uid: UID,
        scopes: &scopes,
        windows: Some(&windows),
        sandboxed: &HashSet::new(),
        entries: &[],
        hung: &[],
    });
    let open = HashSet::from([NodeKey::Program(ProgramKey::Scope(
        "app-reprise-notepad-2.scope".into(),
    ))]);
    let (lines, at) = lines(
        &f,
        &procs,
        &open,
        (Col::Name, true),
        false,
        &mut HashSet::new(),
    );
    assert_eq!(
        shown(&lines[..at.background]),
        [
            "a.txt - Notepad",
            "b.txt - Notepad",
            "  notepad: b.txt - Notepad",
            "  notepad: c.txt - Notepad",
            "foot",
        ],
        "a program with a name of its own shows no title"
    );
}

#[test]
fn a_closed_process_branch_shows_its_subtrees_cpu_and_an_open_one_its_own() {
    let mut procs = procs();
    procs.push(p(42, 41, "yes", UID, 50.0));
    let windows = [window(2, "foot", 40)];
    let f = forest_of(&procs, Some(&windows));
    let cpu = |open: &[NodeKey]| {
        let open = open.iter().cloned().collect();
        let (lines, _) = lines(
            &f,
            &procs,
            &open,
            (Col::Name, true),
            false,
            &mut HashSet::new(),
        );
        (lines.iter())
            .take_while(|l| l.program == lines[0].program)
            .map(|l| format!("{}{} {}", "  ".repeat(l.depth), l.name, l.sums.cpu))
            .collect::<Vec<_>>()
    };
    let foot = NodeKey::Program(ProgramKey::App("foot".into()));
    let (term, shell) = (NodeKey::Process(40, 140), NodeKey::Process(41, 141));
    assert_eq!(cpu(std::slice::from_ref(&foot)), ["foot 51", "  foot 51"]);
    assert_eq!(
        cpu(&[foot.clone(), term.clone()]),
        ["foot 51", "  foot 1", "    bash 50"]
    );
    assert_eq!(
        cpu(&[foot, term, shell]),
        ["foot 51", "  foot 1", "    bash 0", "      yes 50"]
    );
}

#[test]
fn a_program_row_sums_what_its_processes_report_and_blanks_what_none_does() {
    let mut procs = procs();
    procs[7].swap_kb = Some(2_048);
    procs[8].swap_kb = Some(1_024);
    procs[7].gpu_mem = Some(4 << 20);
    procs[7].disk = Some(3 * 1024);
    let windows = [window(1, "reprise.notepad", 30)];
    let f = forest_of(&procs, Some(&windows));
    let (lines, _) = lines(
        &f,
        &procs,
        &HashSet::new(),
        (Col::Name, true),
        false,
        &mut HashSet::new(),
    );
    let notepad = &lines[0];
    assert_eq!(notepad.cell(Col::Memory), "2,000 K");
    assert_eq!(notepad.cell(Col::Swap), "3,072 K");
    assert_eq!(notepad.cell(Col::GpuMemory), "4,096 K");
    assert_eq!(notepad.cell(Col::Disk), "3 KB/s");
    assert_eq!(notepad.cell(Col::Gpu), "");
    let bash = Line {
        sums: Sums::of(&procs[10]),
        ..notepad.clone()
    };
    assert_eq!(bash.cell(Col::Disk), "-", "a rate that cannot be read");
}

#[test]
fn find_returns_a_node_with_its_children() {
    let procs = procs();
    let f = forest_of(&procs, Some(&[]));
    let node = find(&f, &procs, &NodeKey::Process(12, 112)).unwrap();
    let mut all = Vec::new();
    subtree(node, &mut all);
    let pids: Vec<i32> = all.iter().map(|&i| procs[i].pid).collect();
    assert_eq!(pids, [12, 13]);
    assert!(find(&f, &procs, &NodeKey::Process(12, 999)).is_none());
}

#[test]
fn a_process_seen_in_two_scopes_counts_once_and_an_empty_program_blanks_its_figures() {
    let procs = procs();
    let scopes = [
        scope("app-reprise-notepad-1.scope", "reprise.notepad", &[30, 31]),
        scope("app-reprise-spell-1.scope", "reprise.spell", &[31]),
        scope("app-reprise-gone-1.scope", "reprise.gone", &[99]),
    ];
    let f = build(&Session {
        procs: &procs,
        uid: UID,
        scopes: &scopes,
        windows: None,
        sandboxed: &HashSet::new(),
        entries: &[],
        hung: &[],
    });
    assert_eq!(names(&f.programs[0].procs, &procs), ["notepad[spell]"]);
    assert!(f.programs[1].procs.is_empty(), "spell is notepad's already");
    let (lines, _) = lines(
        &f,
        &procs,
        &HashSet::new(),
        (Col::Name, true),
        false,
        &mut HashSet::new(),
    );
    let gone = lines.iter().find(|l| l.name == "reprise.gone").unwrap();
    for col in [Col::Swap, Col::Disk, Col::Gpu, Col::GpuMemory] {
        assert_eq!(gone.cell(col), "", "{col:?} of a program without processes");
    }
}

#[test]
fn a_scope_showing_no_window_is_listed_under_background_and_not_counted_as_a_program() {
    let mut procs = procs();
    procs.push(p(50, 10, "reprise-sound", UID, 0.0));
    procs.push(p(60, 10, "limine-snapper-notify", UID, 0.0));
    let scopes = [
        scope("app-reprise-notepad-1.scope", "reprise.notepad", &[30, 31]),
        scope(
            "app-reprise-reprise\\x2dsound-1.scope",
            "reprise-sound",
            &[50],
        ),
        scope("app-reprise-limine-1.scope", "limine-snapper-notify", &[60]),
    ];
    let windows = [window(1, "reprise.notepad", 30), window(2, "foot", 40)];
    let sandboxed = HashSet::new();
    let session = |windows| Session {
        procs: &procs,
        uid: UID,
        scopes: &scopes,
        windows,
        sandboxed: &sandboxed,
        entries: &[],
        hung: &[],
    };
    let f = build(&session(Some(&windows)));
    let (lines, at) = lines(
        &f,
        &procs,
        &HashSet::new(),
        (Col::Name, true),
        false,
        &mut HashSet::new(),
    );
    assert_eq!(
        shown(&lines[..at.others]),
        [
            "foot",
            "reprise.notepad",
            "limine-snapper-notify",
            "reprise-sound"
        ],
        "the programs showing a window, then the background ones"
    );
    assert_eq!(at.background, 2);
    assert_eq!(programs(&f), 2, "only programs showing a window count");
    assert_eq!(
        count(&f),
        11,
        "a background program's processes still count"
    );
    let by_app = |app: &str| {
        (f.programs.iter())
            .find(|p| p.app.as_ref().is_some_and(|a| a.as_str() == app))
            .unwrap()
    };
    let (sound, limine) = (by_app("reprise-sound"), by_app("limine-snapper-notify"));
    assert!(sound.background && sound.helper && !sound.may_end_task());
    assert!(limine.background && !limine.helper && limine.may_end_task());
    assert!(!by_app("reprise.notepad").background);

    let f = build(&session(None));
    assert!(
        f.programs.iter().all(|p| !p.background),
        "without the compositor's windows every scope is a program"
    );
    assert_eq!(programs(&f), 3);
    let ends: Vec<bool> = f.programs.iter().map(Program::may_end_task).collect();
    assert_eq!(
        ends,
        [true, false, true],
        "a helper is known by its app id alone, so End Task stays greyed for it"
    );
}

#[test]
fn a_helper_with_a_window_is_a_program_that_end_task_may_close() {
    let mut procs = procs();
    procs.push(p(50, 10, "reprise-sound", UID, 0.0));
    let scopes = [scope(
        "app-reprise-reprise\\x2dsound-1.scope",
        "reprise-sound",
        &[50],
    )];
    let windows = [window(1, "reprise.sound", 50)];
    let f = build(&Session {
        procs: &procs,
        uid: UID,
        scopes: &scopes,
        windows: Some(&windows),
        sandboxed: &HashSet::new(),
        entries: &[],
        hung: &[],
    });
    let sound = &f.programs[0];
    assert!(!sound.background && sound.helper && sound.may_end_task());
}

/// A process of the user's started as `line`, its arguments split at spaces.
fn run(pid: i32, ppid: i32, line: &str) -> ProcRow {
    let name = line.split(' ').next().unwrap().rsplit('/').next().unwrap();
    let c = crate::procfs::parse_cmdline(line.replace(' ', "\0").as_bytes(), name);
    ProcRow {
        cmdline: c.line,
        role: c.role,
        hint: c.hint,
        ..p(pid, ppid, name, UID, 0.0)
    }
}

#[test]
fn a_child_shows_its_role_and_same_named_siblings_their_first_argument() {
    let b = "/opt/brave-bin/brave";
    let procs = vec![
        p(10, 1, "systemd", UID, 0.0),
        run(60, 10, b),
        run(61, 60, &format!("{b} --type=zygote --no-zygote-sandbox")),
        run(62, 60, &format!("{b} --type=gpu-process --shared-files")),
        run(
            63,
            60,
            &format!("{b} --type=utility --utility-sub-type=network.mojom.NetworkService"),
        ),
        run(
            64,
            61,
            &format!("{b} --type=renderer --renderer-client-id=7"),
        ),
        run(
            65,
            61,
            &format!("{b} --type=renderer --extension-process --renderer-client-id=8"),
        ),
        run(
            66,
            61,
            &format!("{b} --type=renderer --renderer-client-id=9"),
        ),
        run(70, 10, "/usr/bin/python3 /srv/b/serve.py"),
        run(71, 10, "/usr/bin/python3 /srv/a/watch.py"),
        run(72, 10, "/usr/bin/bash"),
        run(73, 10, "/usr/bin/bash"),
        run(74, 10, "/usr/bin/foot --server"),
        run(75, 10, "/usr/bin/sleep 5"),
    ];
    let scopes = [scope(
        "app-reprise-brave-1.scope",
        "brave-browser",
        &[60, 61, 62, 63, 64, 65, 66],
    )];
    let f = build(&Session {
        procs: &procs,
        uid: UID,
        scopes: &scopes,
        windows: None,
        sandboxed: &HashSet::new(),
        entries: &[],
        hung: &[],
    });
    let open = HashSet::from([
        NodeKey::Program(ProgramKey::Scope("app-reprise-brave-1.scope".into())),
        NodeKey::Process(60, 160),
        NodeKey::Process(61, 161),
    ]);
    let mut hinted = HashSet::new();
    let (lines, _) = super::lines(&f, &procs, &open, (Col::Name, true), true, &mut hinted);
    assert_eq!(
        shown(&lines),
        [
            "brave-browser",
            "  brave",
            "    brave: GPU process",
            "    brave: network service",
            "    brave: zygote",
            "      brave: extension",
            "      brave: renderer",
            "      brave: renderer",
            "bash",
            "bash",
            "foot",
            "python3: serve.py",
            "python3: watch.py",
            "sleep",
            "systemd",
        ],
        "sorted by the name shown; a lone sleep and identical shells show their names alone"
    );
    let renderer = lines.iter().find(|l| l.pid == Some(64)).unwrap();
    assert_eq!(
        renderer.cell(Col::CommandLine),
        "/opt/brave-bin/brave --type=renderer --renderer-client-id=7"
    );
    assert_eq!(
        lines[0].cell(Col::CommandLine),
        "",
        "a program has no command line"
    );
}

#[test]
fn a_shown_hint_stays_after_its_twin_ends_and_the_command_line_fills_only_when_asked() {
    let mut procs = vec![
        p(10, 1, "systemd", UID, 0.0),
        run(70, 10, "/usr/bin/python3 /srv/b/serve.py"),
        run(71, 10, "/usr/bin/python3 /srv/a/watch.py"),
    ];
    let f = |procs: &[ProcRow]| {
        build(&Session {
            procs,
            uid: UID,
            scopes: &[],
            windows: None,
            sandboxed: &HashSet::new(),
            entries: &[],
            hung: &[],
        })
    };
    let names = |procs: &[ProcRow], hinted: &mut HashSet<NodeKey>| {
        let (lines, _) = lines(
            &f(procs),
            procs,
            &HashSet::new(),
            (Col::Name, true),
            false,
            hinted,
        );
        assert!(
            lines.iter().all(|l| l.command.is_empty()),
            "no Command Line column"
        );
        shown(&lines)
    };
    let mut hinted = HashSet::new();
    assert_eq!(
        names(&procs, &mut hinted),
        ["python3: serve.py", "python3: watch.py", "systemd"]
    );
    procs.remove(1);
    assert_eq!(
        names(&procs, &mut hinted),
        ["python3: watch.py", "systemd"],
        "watch.py keeps its hint once serve.py ends"
    );
    assert_eq!(
        hinted,
        HashSet::from([NodeKey::Process(71, 171)]),
        "the ended one is forgotten"
    );
    procs.push(run(72, 10, "/usr/bin/python3 /srv/c/lone.py"));
    let mut fresh = HashSet::new();
    procs.remove(1);
    assert_eq!(
        names(&procs, &mut fresh),
        ["python3", "systemd"],
        "a process alone gains no hint"
    );
}
