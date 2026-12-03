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
    let (lines, at) = lines(&f, &procs, &HashSet::new(), (Col::Name, true));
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
    let (lines, at) = super::lines(&f, &procs, &open, (Col::Cpu, false));
    assert_eq!(
        shown(&lines),
        [
            "reprise.notepad",
            "  notepad",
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
            others: 4
        }
    );
    assert_eq!(lines[0].sums.cpu, 6.0, "a program sums its processes");
    assert_eq!(lines[0].cell(Col::Pid), "");
    assert_eq!(lines[1].cell(Col::Pid), "30");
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
    let (lines, _) = lines(&f, &procs, &HashSet::new(), (Col::Name, true));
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
    let (lines, _) = lines(&f, &procs, &HashSet::new(), (Col::Name, true));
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
    let (lines, at) = lines(&f, &procs, &HashSet::new(), (Col::Name, true));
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

/// Every entry Reprise starts at login is a helper, but for those that open a window of their own.
#[test]
fn the_helpers_are_the_login_entries_without_a_window_of_their_own() {
    const OPEN_WINDOWS: [&str; 2] = ["reprise-notes", "reprise-welcome"];
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../data/autostart");
    let mut ids: Vec<String> = (std::fs::read_dir(dir).unwrap())
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter_map(|n| reprisefs::apps::DesktopId::from_file_name(&n))
        .map(|d| d.stem().to_string())
        .filter(|id| !OPEN_WINDOWS.contains(&id.as_str()))
        .collect();
    ids.sort();
    assert_eq!(ids, HELPERS);
}
