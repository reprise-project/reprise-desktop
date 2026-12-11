use super::*;
use std::os::unix::fs::PermissionsExt;

/// The entry `tool.desktop` holding `keys` in its `[Desktop Entry]` group, names in German.
fn entry(keys: &str) -> AppEntry {
    let id = DesktopId::from_file_name("tool.desktop").unwrap();
    let text = format!("[Desktop Entry]\nType=Application\n{keys}\n");
    super::super::parse_desktop_in(&text, &id, &["de".to_string()]).unwrap()
}

/// An executable file at `path`, its folders made.
fn program(path: &Path) -> PathBuf {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.to_path_buf()
}

fn plan(keys: &str, path_var: &Path) -> Result<LaunchPlan, Refusal> {
    LaunchPlan::with_path(&entry(keys), "xterm", path_var.as_os_str())
}

fn strings(argv: &[OsString]) -> Vec<String> {
    argv.iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn a_plan_runs_its_program_by_absolute_path_with_the_untranslated_name() {
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    let tool = program(&bin.join("tool"));
    let p = plan(
        "Name=Tool\nName[de]=Werkzeug\nIcon=tool\nExec=tool %c %i %f",
        &bin,
    )
    .unwrap();
    assert_eq!(p.main.program, tool);
    assert_eq!(p.main.target, None);
    let tool = tool.to_string_lossy().into_owned();
    assert_eq!(
        strings(&p.argv()),
        [&*tool, "Tool", "--icon", "tool"],
        "%c is Name= as written, whatever the language"
    );
    assert_eq!(
        strings(&p.open_argv(Path::new("/home/u/a b.txt"))),
        [&*tool, "Tool", "--icon", "tool", "/home/u/a b.txt"]
    );

    let named = plan(&format!("Name={tool}\nExec=%c --go"), &bin).unwrap();
    assert_eq!(strings(&named.argv()), [&*tool, "--go"]);
    assert_eq!(
        plan("Name=Tool\nExec=i22-not-on-path", &bin),
        Err(Refusal::Missing("i22-not-on-path".into()))
    );
    let missing = t.path().join("gone/tool").to_string_lossy().into_owned();
    assert_eq!(
        plan(&format!("Name=Tool\nExec={missing}"), &bin),
        Err(Refusal::Missing(missing))
    );
}

#[test]
fn a_relative_program_runs_from_its_folder_and_needs_one_that_exists() {
    let t = tempfile::tempdir().unwrap();
    let game = t.path().join("Game");
    let run = program(&game.join("bin/run.sh"));
    let dir = game.to_string_lossy();
    for exec in ["./bin/run.sh", "bin/run.sh"] {
        let p = plan(&format!("Name=G\nPath={dir}\nExec={exec} --x"), t.path()).unwrap();
        assert_eq!(p.main.program, run, "{exec}");
        assert_eq!(p.dir.as_deref(), Some(&*game));
        assert_eq!(strings(&p.argv())[0], run.to_string_lossy());
    }
    let gone = t.path().join("Gone");
    assert_eq!(
        plan(
            &format!("Name=G\nPath={}\nExec=./run.sh", gone.display()),
            t.path()
        ),
        Err(Refusal::Folder(gone))
    );
    assert_eq!(
        plan("Name=G\nPath=Game\nExec=./run.sh", t.path()),
        Err(Refusal::Folder("Game".into()))
    );
    assert_eq!(
        plan("Name=G\nExec=./bin/run.sh", t.path()),
        Err(Refusal::Relative)
    );
    for exec in ["./bin/../bin/run.sh", "././bin/run.sh", "bin/./run.sh"] {
        assert_eq!(
            plan(&format!("Name=G\nPath={dir}\nExec={exec}"), t.path()),
            Err(Refusal::Dots),
            "{exec}"
        );
    }
    assert_eq!(
        plan(
            &format!("Name=G\nPath={dir}/bin/..\nExec=./run.sh"),
            t.path()
        ),
        Err(Refusal::Dots)
    );
}

#[test]
fn a_link_someone_but_root_can_change_is_refused_by_its_path() {
    let t = tempfile::tempdir().unwrap();
    let real = program(&t.path().join("real/tool"));
    let link = t.path().join("tool");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert_eq!(
        plan(&format!("Name=T\nExec={}", link.display()), t.path()),
        Err(Refusal::Link(link.clone()))
    );
    assert_eq!(
        plan("Name=T\nExec=tool", t.path()),
        Err(Refusal::Link(link)),
        "found on PATH as a link"
    );
    let folder = t.path().join("via");
    std::os::unix::fs::symlink(t.path().join("real"), &folder).unwrap();
    assert_eq!(
        plan(&format!("Name=T\nExec={}/tool", folder.display()), t.path()),
        Err(Refusal::Link(folder.clone()))
    );
    assert_eq!(
        plan(
            &format!("Name=T\nPath={}\nExec=./tool", folder.display()),
            t.path()
        ),
        Err(Refusal::Link(folder))
    );
}

#[test]
fn a_link_only_root_can_change_shows_where_it_leads() {
    let sh = Path::new("/bin/sh");
    let real = std::fs::canonicalize(sh).unwrap();
    let p = plan("Name=S\nExec=/bin/sh -c true", Path::new("/usr/bin")).unwrap();
    assert_eq!(p.main.program, sh);
    match real == sh {
        true => assert_eq!(p.main.target, None),
        false => assert_eq!(p.main.target.as_deref(), Some(&*real)),
    }
    assert_eq!(strings(&p.argv()), ["/bin/sh", "-c", "true"]);
}

#[test]
fn a_link_in_a_sticky_root_folder_is_followed_only_when_root_owns_it() {
    let fixed = |link: &str, store: u32, link_uid: u32| {
        root_fixed_with(Path::new(link), |p| match p.to_str().unwrap() {
            "/" | "/nix" => Some((0, 0o40755)),
            "/nix/store" => Some((0, store)),
            "/nix/store/abc-system" => Some((0, 0o40555)),
            _ => Some((link_uid, 0o120777)),
        })
    };
    let (in_store, below) = ("/nix/store/abc-current", "/nix/store/abc-system/sw");
    assert!(
        fixed(in_store, 0o41775, 0),
        "root's, in a sticky folder its group may write"
    );
    assert!(!fixed(in_store, 0o41775, 1000), "someone else's link in it");
    assert!(!fixed(in_store, 0o40775, 0), "the folder not sticky");
    assert!(
        !fixed(in_store, 0o41777, 0),
        "the folder writable by others"
    );
    assert!(
        fixed(below, 0o41775, 1000),
        "in a root folder no one else writes"
    );
    assert!(!fixed(below, 0o40775, 0), "below a group-writable folder");
}

#[test]
fn a_command_line_that_could_not_show_exactly_is_refused() {
    let bin = Path::new("/usr/bin");
    for (exec, why) in [
        ("/bin/sh -c \"a\\nb\"", Refusal::Characters),
        ("/bin/sh -c \"a\\tb\"", Refusal::Characters),
        ("/bin/sh \"%f\"", Refusal::Quoted),
        ("%f /bin/sh", Refusal::CodedProgram),
        ("%i /bin/sh", Refusal::CodedProgram),
        ("/bin/s%uh", Refusal::CodedProgram),
    ] {
        assert_eq!(
            plan(&format!("Name=S\nExec={exec}"), bin),
            Err(why),
            "{exec}"
        );
    }
    assert_eq!(
        plan("Name=S\nIcon=a\u{a0}b\nExec=/bin/sh %i", bin),
        Err(Refusal::Characters),
        "an icon %i fills in"
    );
}

#[test]
fn an_action_is_planned_as_the_launcher_and_refuses_it_with_its_own_faults() {
    let keys =
        "Name=S\nExec=/bin/sh\nActions=new;\n\n[Desktop Action new]\nName=New\nExec=/bin/sh -c %c";
    let p = plan(keys, Path::new("/usr/bin")).unwrap();
    assert_eq!(
        strings(&p.action_argv("new").unwrap()),
        ["/bin/sh", "-c", "S"]
    );
    assert_eq!(p.action_argv("old"), None);
    let bad = keys.replace("-c %c", "\"%f\"");
    assert_eq!(plan(&bad, Path::new("/usr/bin")), Err(Refusal::Quoted));
}

#[test]
fn a_terminal_launcher_needs_a_terminal_reprise_knows_and_finds() {
    let t = tempfile::tempdir().unwrap();
    let xterm = program(&t.path().join("xterm"));
    program(&t.path().join("kitty"));
    let e = entry("Name=S\nTerminal=true\nExec=/bin/sh -c \"echo 'hi'\"");
    let p = LaunchPlan::with_path(&e, "xterm -hold", t.path().as_os_str()).unwrap();
    assert_eq!(
        strings(&p.argv()),
        [
            &*xterm.to_string_lossy(),
            "-hold",
            "-e",
            "/bin/sh",
            "-c",
            "echo 'hi'"
        ]
    );
    assert_eq!(strings(&p.command_argv()), ["/bin/sh", "-c", "echo 'hi'"]);
    assert_eq!(
        LaunchPlan::with_path(&e, "kitty", t.path().as_os_str()),
        Err(Refusal::Terminal("kitty".into()))
    );
    assert_eq!(
        LaunchPlan::with_path(&e, "foot", t.path().as_os_str()),
        Err(Refusal::Terminal("foot".into())),
        "a known terminal that isn't installed"
    );
}

#[test]
fn a_lone_program_holding_an_equals_sign_is_refused_where_env_would_read_it_as_a_setting() {
    let t = tempfile::tempdir().unwrap();
    program(&t.path().join("xterm"));
    program(&t.path().join("foot"));
    let odd = program(&t.path().join("a=b"));
    let lone = entry(&format!("Name=S\nTerminal=true\nExec={}", odd.display()));
    let path = t.path().as_os_str();
    assert_eq!(
        LaunchPlan::with_path(&lone, "xterm", path),
        Err(Refusal::Equals)
    );
    assert!(
        LaunchPlan::with_path(&lone, "foot", path).is_ok(),
        "foot takes a lone argument as the program"
    );
    let with_arg = entry(&format!("Name=S\nTerminal=true\nExec={} -v", odd.display()));
    assert!(LaunchPlan::with_path(&with_arg, "xterm", path).is_ok());
    let action = entry(&format!(
        "Name=S\nTerminal=true\nExec=/bin/sh -c x\nActions=a;\n\n[Desktop Action a]\nName=A\nExec={}",
        odd.display()
    ));
    assert_eq!(
        LaunchPlan::with_path(&action, "xterm", path),
        Err(Refusal::Equals),
        "an action's lone program too"
    );
}

#[test]
fn a_document_shortcut_names_the_file_it_opens() {
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    program(&bin.join("xdg-open"));
    program(&bin.join("xterm"));
    let notes = t.path().join("My notes.txt");
    std::fs::write(&notes, "n").unwrap();
    let doc = plan(
        &format!("Name=D\nExec=xdg-open \"{}\"", notes.display()),
        &bin,
    )
    .unwrap();
    assert_eq!(doc.opens_file(), Some(notes.clone()));
    for exec in [
        "xdg-open https://example.org/".to_string(),
        "xdg-open notes.txt".to_string(),
        format!("xdg-open \"{0}\" \"{0}\"", notes.display()),
        "xdg-open".to_string(),
    ] {
        let p = plan(&format!("Name=D\nExec={exec}"), &bin).unwrap();
        assert_eq!(p.opens_file(), None, "{exec}");
    }
    let elsewhere = program(&t.path().join("other/xdg-open"));
    let exec = format!("{} \"{}\"", elsewhere.display(), notes.display());
    let p = plan(&format!("Name=D\nExec={exec}"), &bin).unwrap();
    assert_eq!(
        p.opens_file(),
        None,
        "a program of that name elsewhere runs as itself"
    );
    let exec = format!("xdg-open \"{}\"", notes.display());
    let p = plan(&format!("Name=D\nTerminal=true\nExec={exec}"), &bin);
    assert_eq!(
        p.map(|p| p.opens_file()),
        Ok(None),
        "in a terminal it runs as written"
    );
}

/// Only a regular file that can't run as a program opens by type; any other target keeps
/// `xdg-open`, as a shortcut to `/usr/bin/reboot` must.
#[test]
fn a_document_shortcut_opens_only_a_file_with_no_execute_bit() {
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    program(&bin.join("xdg-open"));
    let opens = |file: &Path| {
        let exec = format!("Name=D\nExec=xdg-open {}", file.display());
        plan(&exec, &bin).unwrap().opens_file()
    };
    let notes = t.path().join("notes.txt");
    std::fs::write(&notes, "n").unwrap();
    assert_eq!(opens(&notes), Some(notes.clone()));
    let elf = t.path().join("reboot");
    std::fs::write(&elf, b"\x7fELF\x02\x01\x01").unwrap();
    std::fs::set_permissions(&elf, std::fs::Permissions::from_mode(0o755)).unwrap();
    let script = program(&t.path().join("run.sh"));
    let group = t.path().join("group.txt");
    std::fs::write(&group, "n").unwrap();
    std::fs::set_permissions(&group, std::fs::Permissions::from_mode(0o654)).unwrap();
    let folder = t.path().join("Backup.zip");
    std::fs::create_dir(&folder).unwrap();
    let link = t.path().join("link.txt");
    std::os::unix::fs::symlink(&notes, &link).unwrap();
    for (file, what) in [
        (&elf, "a binary"),
        (&script, "a script"),
        (&group, "a file only its group may run"),
        (&folder, "a folder named like an archive"),
        (&link, "a symlink to a document"),
        (&t.path().join("gone.txt"), "a file that is gone"),
    ] {
        assert_eq!(opens(file), None, "{what}");
    }
}

#[test]
fn a_written_launcher_passes_the_launch_plan() {
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    let opener = program(&bin.join("xdg-open"));
    let opener = opener.to_string_lossy().into_owned();
    let id = DesktopId::from_file_name("tool.desktop").unwrap();
    for file in [
        "/home/u/a b.png",
        "/home/u/a\u{a0}b.png",
        "/home/u/Shot at 10.00.00\u{202f}AM.png",
        "/tmp/a\u{3000}b",
    ] {
        let command = super::super::open_command_for(Path::new(file)).unwrap();
        let Some(text) =
            super::super::launcher_text("Shot", None, super::super::Launch::Exec(&command))
        else {
            continue;
        };
        let entry = super::super::parse_desktop_in(&text, &id, &[]).unwrap();
        let planned = LaunchPlan::with_path(&entry, "xterm", bin.as_os_str());
        assert_eq!(
            planned.map(|p| strings(&p.argv())),
            Ok(vec![opener.clone(), file.to_string()]),
            "{file:?}"
        );
    }
    let command = super::super::open_command_for(Path::new("/home/u/a b.png")).unwrap();
    assert!(
        super::super::launcher_text("Shot", None, super::super::Launch::Exec(&command)).is_some(),
        "a plain space is written"
    );
}

#[test]
fn open_argvs_starts_once_per_file_once_for_a_list_and_never_without_a_file() {
    let t = tempfile::tempdir().unwrap();
    let bin = t.path().join("bin");
    let tool = program(&bin.join("tool")).to_string_lossy().into_owned();
    let paths = [PathBuf::from("/home/u/a b.txt"), PathBuf::from("/home/u/c")];
    let starts = |exec: &str, paths: &[PathBuf]| -> Vec<Vec<String>> {
        let p = plan(&format!("Name=T\nExec={exec}"), &bin).unwrap();
        p.open_argvs(paths).iter().map(|a| strings(a)).collect()
    };
    assert_eq!(starts("tool --go", &paths), Vec::<Vec<String>>::new());
    assert_eq!(
        starts("tool %f", &paths),
        [vec![&*tool, "/home/u/a b.txt"], vec![&*tool, "/home/u/c"]]
    );
    assert_eq!(
        starts("tool %F", &paths),
        [vec![&*tool, "/home/u/a b.txt", "/home/u/c"]]
    );
    assert_eq!(
        starts("tool %U", &paths),
        [vec![&*tool, "file:///home/u/a%20b.txt", "file:///home/u/c"]]
    );
    for exec in ["tool %f", "tool %F", "tool %U"] {
        assert_eq!(starts(exec, &[]), Vec::<Vec<String>>::new(), "{exec}");
    }
}
