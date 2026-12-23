use super::*;

/// Opening an executable script runs it in its own folder once the token it asks for is in,
/// handed that token; a +x picture and a script without the execute bit open in their programs,
/// and a script whose interpreter is missing gets a box.
#[test]
fn opening_an_executable_script_runs_it_in_its_folder_with_its_token() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let put = |name: &str, bytes: &[u8], mode: u32| {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).expect("write");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).expect("chmod");
        p
    };
    put(
        "a.sh",
        b"#!/bin/sh\nprintf %s \"$XDG_ACTIVATION_TOKEN\" >part && mv part ran\n",
        0o755,
    );
    put("b.sh", b"#!/no/such/shell\n", 0o755);
    let photo = put("c.png", b"\x89PNG\r\n\x1a\n", 0o755);
    let plain = put("d.sh", b"#!/bin/sh\ntouch ran\n", 0o644);
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = opener_index();
    let names: Vec<&str> = ex.sv.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["a.sh", "b.sh", "c.png", "d.sh"]);
    let open_as = |i: usize, how, ex: &mut Explorer, ctx: &mut Ctx| {
        ex.sv.selection.set_only(Some(i));
        ex.open_selected_as(how, ctx)
    };
    let marker = dir.path().join("ran");
    let ran = || {
        let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !marker.exists() {
            assert!(
                std::time::Instant::now() < end,
                "the script ran in its folder"
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let token = std::fs::read_to_string(&marker).unwrap();
        std::fs::remove_file(&marker).unwrap();
        token
    };

    let reply = open_as(0, ScriptOpen::Run, &mut ex, &mut ctx);
    assert!(reply.spawn.is_empty(), "run, not opened");
    assert_eq!(reply.handoffs, 1, "a token is asked for");
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!marker.exists(), "nothing runs before the token");
    hand(&mut ex, Some("run"), &mut ctx);
    assert_eq!(ran(), "run");
    assert!(ex.dialog().is_none());
    let open =
        |i: usize, ex: &mut Explorer, ctx: &mut Ctx| open_as(i, ScriptOpen::Terminal, ex, ctx);
    assert!(
        open(0, &mut ex, &mut ctx).spawn.is_empty(),
        "run, not opened"
    );
    hand(&mut ex, Some("in a terminal"), &mut ctx);
    assert_eq!(ran(), "in a terminal");
    assert!(ex.dialog().is_none());
    let state = super::scratch();
    let term_argv = std::fs::read_to_string(state.join("term-argv")).expect("the terminal ran");
    let a_sh = dir.path().join("a.sh");
    let term_argv: Vec<&str> = term_argv.lines().collect();
    assert_eq!(
        term_argv[..3],
        ["-e", "/bin/sh", "-c"],
        "the config's terminal keeps it open"
    );
    let [title, _ended, _ask, script] = term_argv[term_argv.len() - 4..] else {
        unreachable!("four of them");
    };
    assert_eq!((title, script), ("a.sh", a_sh.to_str().unwrap()));

    open(1, &mut ex, &mut ctx);
    hand(&mut ex, Some("b"), &mut ctx);
    match ex.take_up().expect("the error box is up") {
        crate::dialogs::Dialog::Message { title, text, .. } => {
            assert_eq!(title, "b.sh");
            assert_eq!(
                text,
                "Cannot run b.sh: The program that runs it was not found."
            );
        }
        _ => panic!("a failed run raises a message box"),
    }

    for (i, path) in [(2, photo), (3, plain)] {
        let reply = open(i, &mut ex, &mut ctx);
        assert_eq!(reply.spawn.len(), 1);
        assert_eq!(
            reply.spawn[0].last(),
            Some(&path.into_os_string()),
            "opened"
        );
        assert_eq!(reply.handoffs, 0, "the host asks for the opener's token");
    }
}

/// The script question's buttons hold their labels inside the focus ring under every interface
/// and text size.
#[test]
fn the_script_question_fits_its_button_labels() {
    use reprisekit::controls::dlgtemplate::{self, BUTTON_IDS};
    const FOCUS_INSET: i32 = 4;
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(std::env::temp_dir()), &mut ctx);
    let path = std::path::Path::new("/tmp/a.sh");
    let asked = reprisefs::program::Question::new(path, reprisefs::program::Asked::Script);
    ex.ask_run(path, Vec::new(), ScriptOpen::Run, asked, &mut ctx);
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the script question is up");
    };
    let over = reprisekit::interfaces::overflows(|_, theme, text| {
        let px = theme.fonts.size_px;
        let lay = c.layout(text, px, theme.text);
        let form = dlgtemplate::form(&lay, None, &c.buttons(), 0);
        form.drawn_with(&theme.paint());
        c.buttons()
            .iter()
            .zip(BUTTON_IDS)
            .filter_map(|(label, id)| {
                let ink = text.ink_width(&reprisekit::text::split_mnemonic(label).0, false, px);
                let by = ink + 2 * FOCUS_INSET - form.rect(id)?.width;
                (by > 0).then(|| ("script question".to_string(), id, by))
            })
            .collect()
    });
    assert!(over.is_empty(), "{over:#?}");
}

#[test]
fn mount_wears_the_shield_for_a_standard_account() {
    use reprisekit::controls::dlgtemplate::BUTTON_IDS;
    let mounts = |admin: bool| {
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(std::env::temp_dir()), &mut ctx);
        ex.admin = admin.into();
        ex.ask_mount_image("/tmp/a.iso".into(), &mut ctx);
        let form = ex.box_form(ctx.size).expect("the mount question's form");
        BUTTON_IDS[..2]
            .iter()
            .map(|id| form.item(id).expect("a button").shield)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        mounts(false),
        [true, false],
        "Mount wears it, Cancel does not"
    );
    assert_eq!(mounts(true), [false, false]);
}

/// A script without the execute bit opens in Notepad unasked, though another program declares its
/// type.
#[test]
fn opening_a_script_that_may_not_run_opens_notepad() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let script = dir.path().join("a.txt");
    std::fs::write(&script, b"#!/bin/sh\n").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let mut apps = opener_index().to_vec();
    let text = "[Desktop Entry]\nType=Application\nName=Notepad\nExec=reprise-notepad %f\n";
    let id = "reprise-notepad.desktop".parse().unwrap();
    apps.push(reprisefs::apps::parse_desktop(text, &id).expect("an entry"));
    ex.app_index = apps.into();
    ex.sv.selection.set_only(Some(0));
    let reply = ex.open_selected(&mut ctx);
    assert!(ex.dialog().is_none(), "no box");
    let argv = ["reprise-notepad".into(), script.into_os_string()];
    assert_eq!(reply.spawn, [argv]);
}

/// Opening an executable script asks Run / Run in Terminal / Open in Notepad / Cancel before
/// anything runs, and no answer is remembered.
#[test]
fn opening_an_executable_script_asks_before_it_runs() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let script = dir.path().join("a.sh");
    std::fs::write(&script, b"#!/bin/sh\ntouch ran\n").expect("write");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let marker = dir.path().join("ran");
    let asked = |ex: &crate::Explorer| match ex.dialog() {
        Some(crate::dialogs::Dialog::Confirm(c)) => {
            assert_eq!(c.title, "Open File");
            assert_eq!(
                c.buttons(),
                ["&Run", "Run in &Terminal", "Open in &Notepad", "Cancel"]
            );
            c.script.is_some()
        }
        _ => false,
    };

    ex.sv.selection.set_only(Some(0));
    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty(), "nothing spawns before the answer");
    assert!(asked(&ex), "the question is up");
    std::thread::sleep(std::time::Duration::from_millis(100));
    assert!(!marker.exists(), "the script did not run");

    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[2]), &mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(
        reply.spawn,
        [vec![
            std::ffi::OsString::from("reprise-notepad"),
            script.clone().into_os_string()
        ]],
        "Open in Notepad"
    );
    assert!(!marker.exists());

    ex.open_selected(&mut ctx);
    assert!(asked(&ex), "Notepad is not remembered");
    ex.dialog_outcome(Event::Pressed(BUTTON_IDS[3]), &mut ctx);
    assert!(ex.dialog().is_none(), "Cancel closes it");

    ex.open_selected(&mut ctx);
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(ex.dialog().is_none(), "Enter closes it");
    assert_eq!(reply.handoffs, 0, "Enter cancels");

    ex.open_selected(&mut ctx);
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert!(reply.spawn.is_empty(), "Run runs it, not an opener");
    assert_eq!(reply.handoffs, 1, "Run asks for the token");
    hand(&mut ex, Some("run"), &mut ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !marker.exists() {
        assert!(std::time::Instant::now() < end, "Run ran the script");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::fs::remove_file(&marker).unwrap();

    ex.open_selected(&mut ctx);
    assert!(asked(&ex), "Run is not remembered");
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[1]), &mut ctx);
    assert_eq!(reply.handoffs, 1, "Run in Terminal asks for the token");
    match ex.launches.back() {
        Some(crate::Launch::Run(path, argv, ..)) => {
            assert_eq!(*path, script);
            assert_ne!(argv[0], script, "a terminal runs it");
            assert_eq!(argv.last(), Some(&script.clone().into_os_string()));
        }
        _ => panic!("nothing runs"),
    }
    ex.launches.clear();

    ex.open_selected(&mut ctx);
    assert!(asked(&ex), "Run in Terminal is not remembered");
}

/// Opening a launcher not allowed to launch yet asks on a consent box naming its program, which
/// holds back a key typed as it opens; Open as Text opens Notepad, Cancel is the default, and
/// Allow Launching launches only the bytes the box showed: a file rewritten meanwhile is asked
/// about again.
#[test]
fn opening_a_launcher_not_allowed_yet_asks_and_allow_launching_launches_what_it_showed() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    use reprisekit::textedit::keysym;
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("i22calc.desktop");
    let entry =
        |exec: &str| format!("[Desktop Entry]\nType=Application\nName=I22 Calc\nExec={exec}\n");
    std::fs::write(&path, entry("true")).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));
    let open = |ex: &mut Explorer, ctx: &mut Ctx| {
        let reply = ex.open_selected(ctx);
        assert!(reply.spawn.is_empty(), "nothing opens before the answer");
        assert_eq!(
            question(ex).expect("the launcher box is up"),
            ["Allow &Launching", "Open as &Text", "Cancel"]
        );
        assert!(ex.box_form(ctx.size).unwrap().is_consent(), "a consent box");
    };
    let text = |ex: &Explorer| match ex.dialog() {
        Some(crate::dialogs::Dialog::Confirm(c)) => c.text.clone(),
        _ => String::new(),
    };

    open(&mut ex, &mut ctx);
    assert!(
        text(&ex).contains("\nProgram: /")
            && text(&ex).ends_with("/true\nName: I22 Calc\nFile: i22calc.desktop"),
        "{}",
        text(&ex)
    );
    ex.dialog_event(repriseapp::Event::Focus(true), &mut ctx);
    let enter = repriseapp::Event::Key(repriseapp::KeyInput {
        sym: keysym::RETURN,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    });
    ex.dialog_event(enter, &mut ctx);
    assert!(
        question(&ex).is_some(),
        "a key as the box opens is held back"
    );
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[1]), &mut ctx);
    assert_eq!(
        reply.spawn,
        [vec![
            std::ffi::OsString::from("reprise-notepad"),
            path.clone().into_os_string()
        ]],
        "Open as Text"
    );

    open(&mut ex, &mut ctx);
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(
        ex.dialog().is_none() && reply.spawn.is_empty(),
        "Cancel, the default"
    );

    open(&mut ex, &mut ctx);
    std::fs::write(&path, entry("ruin")).expect("write");
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert!(reply.spawn.is_empty(), "nothing launches");
    assert!(text(&ex).contains("ruin"), "asked again: {}", text(&ex));
    assert!(
        text(&ex).starts_with("This file changed after Reprise showed it."),
        "the second box says the file changed: {}",
        text(&ex)
    );
    assert!(
        reprisefs::apps::read_trusted(&path).is_none(),
        "nothing marked"
    );
    ex.dialog_outcome(Event::Default, &mut ctx);

    std::fs::write(&path, entry("true")).expect("write");
    open(&mut ex, &mut ctx);
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert!(ex.dialog().is_none(), "Allow Launching closes the box");
    if reprisefs::apps::read_trusted(&path).is_none() {
        eprintln!("SKIPPED: {} takes no user xattrs", dir.path().display());
        return;
    }
    assert_eq!(reply.spawn.len(), 1, "Allow Launching launches it");
    let ran = std::path::Path::new(&reply.spawn[0][0]);
    assert!(
        ran.is_absolute() && ran.file_name() == Some("true".as_ref()),
        "the plan's program by its path: {ran:?}"
    );
}

/// An untrusted launcher's own menu row Allow Launching raises the box opening it raises, and
/// launches nothing; in a multi-selection it greys, and a launcher allowed already has none.
#[test]
fn allow_launching_from_the_item_menu_asks_with_the_launcher_box() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event, menu::MenuItem};
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("i22calc.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=I22 Calc\nExec=true\n";
    std::fs::write(&path, text).expect("write");
    std::fs::write(dir.path().join("readme.txt"), "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let at = |ex: &crate::Explorer| ex.items.iter().position(|it| it.path == path);
    let launcher = at(&ex).expect("the launcher is listed");
    let other = (launcher + 1) % 2;
    let row = |ex: &mut crate::Explorer, ctx: &mut Ctx| {
        ex.entry_menu_at(at(ex).expect("listed"), (0, 0), ctx, false);
        let m = ex.popup.as_ref().expect("the menu is up").menu();
        (0..m.items().len()).find_map(|i| match &m.items()[i] {
            MenuItem::Entry { label, enabled, .. } if label == "Allow Launching" => {
                Some((m.command(&[i]), *enabled))
            }
            _ => None,
        })
    };

    ex.sv.selection.set_only(Some(launcher));
    let (command, enabled) = row(&mut ex, &mut ctx).expect("Allow Launching is offered");
    assert!(enabled);
    let reply = ex.run(command.clone(), &mut ctx);
    assert!(reply.spawn.is_empty(), "nothing launches before the answer");
    assert_eq!(
        question(&ex).expect("the launcher box is up"),
        ["Allow &Launching", "Open as &Text", "Cancel"]
    );
    ex.dialog_outcome(Event::Default, &mut ctx);

    ex.sv.selection.set.insert(other);
    let (_, enabled) = row(&mut ex, &mut ctx).expect("still listed");
    assert!(!enabled, "greyed in a multi-selection");

    ex.sv.selection.set_only(Some(launcher));
    ex.run(command, &mut ctx);
    ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    if reprisefs::apps::read_trusted(&path).is_none() {
        eprintln!("SKIPPED: {} takes no user xattrs", dir.path().display());
        return;
    }
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(at(&ex));
    assert_eq!(
        row(&mut ex, &mut ctx),
        None,
        "an allowed launcher has no row"
    );
}

/// A launcher whose command line is too long to show whole gets the box saying Reprise can't
/// allow it, with Open as Text and Cancel only.
#[test]
fn a_launcher_too_long_to_show_whole_offers_open_as_text_and_no_allow_launching() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("long.desktop");
    let exec = format!("true{}", " --flag".repeat(100));
    let text = format!("[Desktop Entry]\nType=Application\nName=Long\nExec={exec}\n");
    std::fs::write(&path, text).expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));

    ex.open_selected(&mut ctx);
    assert_eq!(
        question(&ex).expect("the launcher box is up"),
        ["Open as &Text", "Cancel"]
    );
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Confirm(c)) => {
            assert!(c.text.contains("too long to show"), "{}", c.text)
        }
        _ => unreachable!(),
    }
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert_eq!(
        reply.spawn,
        [vec![
            std::ffi::OsString::from("reprise-notepad"),
            path.clone().into_os_string()
        ]],
        "Open as Text"
    );
    assert!(reprisefs::apps::read_trusted(&path).is_none(), "not marked");
}

/// The question up in `ex`, as its buttons.
fn question(ex: &crate::Explorer) -> Option<Vec<String>> {
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Confirm(c)) if c.script.is_some() || c.launcher.is_some() => {
            assert_eq!(c.title, "Open File");
            Some(c.buttons())
        }
        _ => None,
    }
}

/// An index of one program, opening `types`.
fn handler_of(types: &str) -> AppIndex {
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=W\nExec=wine start /unix %f\nMimeType={types};\n"
    );
    vec![reprisefs::apps::parse_desktop(&text, &"w.desktop".parse().unwrap()).expect("an entry")]
        .into()
}

/// Opening an executable ELF file asks Run / Cancel, whatever its name; Run runs it.
#[test]
fn opening_an_elf_file_asks_run_or_cancel() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let elf = dir.path().join("invoice.pdf");
    std::fs::write(&elf, b"\x7fELF\x02\x01\x01\0").expect("write");
    std::fs::set_permissions(&elf, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));

    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty(), "nothing spawns before the answer");
    assert_eq!(
        question(&ex).expect("the question is up"),
        ["&Run", "Cancel"]
    );
    ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(ex.dialog().is_none(), "Cancel, the default, closes it");

    ex.open_selected(&mut ctx);
    ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    hand(&mut ex, Some("run"), &mut ctx);
    match ex.take_up() {
        Some(crate::dialogs::Dialog::Message { text, .. }) => assert_eq!(
            text,
            "Cannot run invoice.pdf: It is not a program this computer can run."
        ),
        _ => panic!("Run tried to run it"),
    }
}

/// A window on `dir` where a program in `bin` opens text files, and `.exe` files after a question.
fn explorer_with_opener(dir: &Path, bin: &Path, ctx: &mut repriseapp::Ctx) -> crate::Explorer {
    let mut ex = test_explorer(Place::Folder(dir.to_path_buf()), ctx);
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
        "50:application/x-msdownload:*.exe\n50:text/plain:*.txt\n",
    ]));
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Opener\nExec={} %f\n\
         MimeType=application/x-msdownload;text/plain;\n",
        program_in(bin, "opener").display()
    );
    let entry = reprisefs::apps::parse_desktop(&text, &"opener.desktop".parse().unwrap());
    ex.app_index = vec![entry.expect("an entry")].into();
    ex
}

/// The names of the files `reply` starts a program on.
fn opened_names(reply: &repriseapp::Reply) -> Vec<String> {
    let name = |argv: &Vec<std::ffi::OsString>| {
        let name = Path::new(&argv[1]).file_name().expect("a file");
        name.to_string_lossy().into_owned()
    };
    reply.spawn.iter().map(name).collect()
}

#[test]
fn of_several_files_opened_together_the_documents_wait_for_the_question_about_a_program() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    for (name, bytes) in [
        ("a.txt", &b"a"[..]),
        ("setup.exe", b"MZ\x90\0"),
        ("z.txt", b"z"),
    ] {
        std::fs::write(dir.path().join(name), bytes).expect("write");
    }
    let mut ctx = test_ctx();
    let bin = tempfile::tempdir().expect("a temp dir");
    let mut ex = explorer_with_opener(dir.path(), bin.path(), &mut ctx);
    ex.sv.selection.set = (0..3).collect();

    let reply = ex.open_selected(&mut ctx);
    assert!(question(&ex).is_some(), "the question is up");
    assert!(reply.spawn.is_empty(), "nothing opens over it");
    ex.dialog_outcome(Event::Default, &mut ctx);
    let reply = ex.event(repriseapp::MAIN, repriseapp::Event::Wake, &mut ctx);
    assert_eq!(opened_names(&reply), ["a.txt", "z.txt"]);
    assert!(!ex.busy(), "none is left to open");
}

#[test]
fn a_file_that_does_not_answer_holds_back_only_what_was_opened_with_it_and_not_for_long() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "b.txt", "dead.txt", "z.txt"] {
        std::fs::write(dir.path().join(name), name).expect("write");
    }
    let mut ctx = test_ctx();
    let bin = tempfile::tempdir().expect("a temp dir");
    let mut ex = explorer_with_opener(dir.path(), bin.path(), &mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(20);
    let mut open = |ex: &mut crate::Explorer, rows: &[usize]| {
        ex.sv.selection.set = rows.iter().copied().collect();
        opened_names(&ex.open_selected(&mut ctx))
    };
    let gate = Arc::new(std::sync::RwLock::new(()));
    let _shut = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    assert!(open(&mut ex, &[2]).is_empty(), "dead.txt does not answer");
    ex.held = None;
    assert_eq!(open(&mut ex, &[0, 1]), ["a.txt", "b.txt"]);

    assert!(open(&mut ex, &[1, 2]).is_empty(), "b.txt waits for it");
    assert_eq!(open(&mut ex, &[3]), ["z.txt"], "another opens at once");
    let end = std::time::Instant::now() + crate::LIST_WAIT;
    let mut opened = Vec::new();
    while opened.is_empty() {
        assert!(std::time::Instant::now() < end, "b.txt opens");
        std::thread::sleep(std::time::Duration::from_millis(5));
        let reply = ex.event(repriseapp::MAIN, repriseapp::Event::Wake, &mut ctx);
        opened = opened_names(&reply);
    }
    assert!(opened.contains(&"b.txt".to_string()), "{opened:?}");
}

/// Opening a type its program runs (a `.exe` under Wine) asks Run / Cancel before the program opens
/// it, with or without the execute bit, and once its token is in only while it is the file shown.
#[test]
fn opening_a_runnable_type_asks_before_its_program_opens_it() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    let dir = tempfile::tempdir().expect("a temp dir");
    let exe = dir.path().join("setup.exe");
    std::fs::write(&exe, b"MZ\x90\0").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
        "50:application/x-msdownload:*.exe\n",
    ]));
    let bin = tempfile::tempdir().expect("a temp dir");
    let opener = program_in(bin.path(), "opener");
    let script = "#!/bin/sh\nprintf %s \"$1\" >\"$0.part\" && mv \"$0.part\" \"$0.ran\"\n";
    std::fs::write(&opener, script).expect("write");
    let ran = bin.path().join("opener.ran");
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=Opener\nExec={} %f\n\
         MimeType=application/x-msdownload;\n",
        opener.display()
    );
    let entry = reprisefs::apps::parse_desktop(&text, &"opener.desktop".parse().unwrap());
    ex.app_index = vec![entry.expect("an entry")].into();
    ex.sv.selection.set_only(Some(0));

    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty(), "nothing opens before the answer");
    assert_eq!(
        question(&ex).expect("the question is up"),
        ["&Run", "Cancel"]
    );
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(
        reply.spawn.is_empty() && ex.dialog().is_none(),
        "Cancel, the default, opens nothing"
    );

    let run = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.open_selected(ctx);
        let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), ctx);
        assert!(reply.spawn.is_empty(), "Explorer starts it itself");
        assert_eq!(reply.handoffs, 1, "once its token is in");
    };
    run(&mut ex, &mut ctx);
    // Past the change time's granularity.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&exe, b"MZ\x90\0swapped").expect("write");
    hand(&mut ex, Some("run"), &mut ctx);
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Message { text, .. }) => {
            assert!(
                text.contains("setup.exe") && text.contains("changed"),
                "{text}"
            )
        }
        other => panic!("no box: {:?}", other.is_some()),
    }
    ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(!ran.exists(), "nothing started");

    run(&mut ex, &mut ctx);
    hand(&mut ex, Some("run"), &mut ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !ran.exists() {
        assert!(std::time::Instant::now() < end, "its program opens it");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        std::fs::read_to_string(&ran).unwrap(),
        exe.to_string_lossy()
    );
}

/// Without a program for it, a file of a runnable type or an untyped one starting with `MZ` puts up Open With at
/// once: a Run there could run nothing.
#[test]
fn opening_a_runnable_type_no_program_takes_asks_open_with() {
    for name in ["setup.pif", "invoice"] {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join(name), b"MZ\x90\0").expect("write");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
            "50:application/x-wine-extension-pif:*.pif\n",
        ]));
        ex.app_index = opener_index();
        ex.sv.selection.set_only(Some(0));
        let reply = ex.open_selected(&mut ctx);
        assert!(reply.spawn.is_empty(), "{name}: nothing runs");
        assert!(
            matches!(ex.dialog(), Some(crate::dialogs::Dialog::ChooseProgram(_))),
            "{name}"
        );
    }
}

/// A file that changes while its question is up, or before its launch token is in, gets no execute
/// bit and does not start.
#[test]
fn an_answer_starts_only_the_file_the_box_showed() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let tool = dir.path().join("tool");
    let put = |bytes: &[u8], mode| {
        let new = dir.path().join(".new");
        std::fs::write(&new, bytes).expect("write");
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(mode)).expect("chmod");
        std::fs::rename(&new, &tool).expect("rename");
    };
    let mut ctx = test_ctx();
    for (mode, late) in [(0o644, false), (0o755, false), (0o755, true)] {
        put(b"\x7fELF", mode);
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.app_index = opener_index();
        ex.sv.selection.set_only(Some(0));
        ex.open_selected(&mut ctx);
        assert!(question(&ex).is_some(), "the question is up");
        if !late {
            put(b"\x7fELF", mode);
        }
        let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
        assert_eq!(reply.handoffs, usize::from(late));
        if late {
            put(b"\x7fELF", mode);
            hand(&mut ex, Some("run"), &mut ctx);
        }
        match ex.dialog() {
            Some(crate::dialogs::Dialog::Message { text, .. }) => {
                assert!(text.contains("changed"), "{text}")
            }
            other => panic!("no box: {:?}", other.is_some()),
        }
        let now = std::fs::metadata(&tool).expect("stat").permissions().mode();
        assert_eq!(now & 0o777, mode);
    }
}

#[test]
fn add_to_start_menu_says_the_folder_in_the_status_bar_or_a_box() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.AppImage", "b.AppImage"] {
        std::fs::write(dir.path().join(name), "").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
        "60:application/vnd.appimage:*.AppImage\n",
    ]));
    let added = || {
        Some(reprisefs::appimage::Added {
            name: "Tool".into(),
            folder: "Office",
        })
    };
    let path = dir.path().join("a.AppImage");
    const SAID: &str = "'Tool' was added to the Start menu, in Office.";
    ex.sv.selection.set_only(Some(0));
    ex.start_menu_changed(path.clone(), added(), &mut ctx);
    assert_eq!(ex.status.panels[0].text, SAID);
    ex.refresh(&mut ctx);
    assert_eq!(ex.status.panels[0].text, SAID, "the list read again");
    ex.sv.selection.set_only(Some(1));
    ex.refresh_chrome(&mut ctx);
    assert_ne!(ex.status.panels[0].text, SAID);
    ex.sv.selection.set_only(Some(0));
    ex.refresh_chrome(&mut ctx);
    assert_ne!(ex.status.panels[0].text, SAID, "said once");
    ex.start_menu_changed(path.clone(), added(), &mut ctx);
    ex.start_menu_changed(path.clone(), None, &mut ctx);
    assert_ne!(ex.status.panels[0].text, SAID, "taken back");
    assert!(ex.dialog().is_none());
    ex.settings.status_bar = false;
    ex.start_menu_changed(path.clone(), added(), &mut ctx);
    assert!(
        matches!(
            ex.dialog(),
            Some(crate::dialogs::Dialog::Message { warning: true, .. })
        ),
        "no status bar to say it in, and no error"
    );

    let mut ctx = super::shell::glass(false);
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
        "60:application/vnd.appimage:*.AppImage\n",
    ]));
    ex.settings.status_bar = true;
    ex.sv.selection.set_only(Some(0));
    assert_eq!(ex.lone_startable().as_ref(), Some(&path));
    ex.start_menu_changed(path, added(), &mut ctx);
    assert!(ex.dialog().is_some(), "Glass draws no status bar");
}

#[test]
fn a_downloaded_program_runs_once_allow_and_run_gives_it_the_execute_bit() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let tool = dir.path().join("tool.AppImage");
    std::fs::write(&tool, "#!/bin/sh\ntouch part && mv part ran\n").expect("write");
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let mode = || std::fs::metadata(&tool).expect("stat").permissions().mode() & 0o777;
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
        "60:application/vnd.appimage:*.AppImage\n",
    ]));
    ex.app_index = opener_index();
    ex.sv.selection.set_only(Some(0));

    ex.open_selected(&mut ctx);
    assert_eq!(
        question(&ex).expect("the question is up"),
        ["&Allow and Run", "Cancel"]
    );
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up");
    };
    assert!(c.text.contains("\"tool.AppImage\""), "{}", c.text);
    let form = ex.box_form((400, 200)).expect("a form");
    assert!(form.is_consent(), "the permission lasts");
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(
        reply.handoffs == 0 && ex.dialog().is_none(),
        "Enter cancels"
    );
    assert_eq!(mode(), 0o644, "Cancel leaves the file as it was");

    ex.open_selected(&mut ctx);
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert_eq!(mode(), 0o744);
    assert_eq!(reply.handoffs, 1, "it runs once its token is in");
    hand(&mut ex, Some("run"), &mut ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !dir.path().join("ran").exists() {
        assert!(std::time::Instant::now() < end, "it ran in its folder");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// Opening a patch, a registry file, an internet shortcut or an HTA asks Run / Cancel first,
/// and Enter cancels.
#[test]
fn opening_a_patch_a_registry_file_a_shortcut_or_an_hta_asks_and_enter_cancels() {
    use reprisekit::controls::form::Event;
    for name in ["x.msp", "x.reg", "x.url", "x.hta"] {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join(name), b"plain").expect("write");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        let globs = format!(
            "50:{}:*.msp\n50:text/x-ms-regedit:*.reg\n\
             50:application/x-mswinurl:*.url\n50:application/hta:*.hta\n",
            reprisefs::program::PATCH_TYPE
        );
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([globs.as_str()]));
        ex.app_index = handler_of(&format!(
            "{};text/x-ms-regedit;application/x-mswinurl;application/hta",
            reprisefs::program::PATCH_TYPE
        ));
        ex.sv.selection.set_only(Some(0));

        let reply = ex.open_selected(&mut ctx);
        assert!(reply.spawn.is_empty(), "{name}: nothing opens first");
        assert_eq!(
            question(&ex).expect("the question is up"),
            ["&Run", "Cancel"]
        );
        let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
            panic!("{name}: the question is up");
        };
        assert_eq!(c.default_button(), 1, "{name}: Cancel is the default");
        let reply = ex.dialog_outcome(Event::Default, &mut ctx);
        assert!(
            reply.spawn.is_empty() && reply.handoffs == 0 && ex.dialog().is_none(),
            "{name}: Enter cancels"
        );
    }
}

#[test]
fn opening_a_file_of_a_type_wine_registers_asks_and_enter_cancels() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("x.pif"), b"plain").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
        "50:application/x-wine-extension-pif:*.pif\n",
    ]));
    ex.app_index = handler_of("application/x-wine-extension-pif");
    ex.sv.selection.set_only(Some(0));

    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty(), "nothing opens first");
    assert_eq!(
        question(&ex).expect("the question is up"),
        ["&Run", "Cancel"]
    );
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up");
    };
    assert_eq!(c.default_button(), 1, "Cancel is the default");
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(
        reply.spawn.is_empty() && reply.handoffs == 0 && ex.dialog().is_none(),
        "Enter cancels"
    );
}

#[test]
fn opening_a_file_whose_program_is_a_wine_association_asks_and_enter_cancels() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let js = dir.path().join("x.js");
    std::fs::write(&js, b"plain").expect("write");
    let index = |id: &str, exec: &str| -> AppIndex {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=E\nExec={exec}\nMimeType=text/javascript;\n"
        );
        vec![reprisefs::apps::parse_desktop(&text, &id.parse().unwrap()).expect("an entry")].into()
    };
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
        "50:text/javascript:*.js\n",
    ]));
    ex.app_index = index(
        "wine-extension-js.desktop",
        "wine start /ProgIDOpen JSFile %f",
    );
    ex.sv.selection.set_only(Some(0));

    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty(), "nothing opens first");
    assert_eq!(
        question(&ex).expect("the question is up"),
        ["&Run", "Cancel"]
    );
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up");
    };
    assert_eq!(c.default_button(), 1, "Cancel is the default");
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(
        reply.spawn.is_empty() && reply.handoffs == 0 && ex.dialog().is_none(),
        "Enter cancels"
    );

    ex.app_index = index("pad.desktop", "pad %f");
    let reply = ex.open_selected(&mut ctx);
    assert!(question(&ex).is_none(), "an editor opens it unasked");
    assert_eq!(reply.spawn.len(), 1);
    assert_eq!(reply.spawn[0].last(), Some(&js.into_os_string()), "opened");
}

/// A file whose type no program opens puts up Open With for it, with Always use unticked.
#[test]
fn opening_a_file_no_program_takes_asks_open_with() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let data = dir.path().join("data.qqz");
    std::fs::write(&data, [0u8, 0xff, 7, 0x80]).expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = opener_index();
    ex.sv.selection.set_only(Some(0));

    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty(), "nothing runs: {reply:?}");
    match ex.dialog() {
        Some(crate::dialogs::Dialog::ChooseProgram(c)) => {
            assert_eq!(c.path, data);
            assert!(!c.ow.always.on, "Always use starts unticked");
        }
        _ => panic!("Open With is up"),
    }
}

#[test]
fn always_use_goes_by_the_name_and_is_greyed_for_one_that_tells_nothing() {
    use reprisekit::controls::openwith::Target;
    let dir = tempfile::tempdir().expect("a temp dir");
    for (name, bytes, mime) in [
        (
            "data.QQZ",
            &b"\0\xff\x07"[..],
            Some("application/x-extension-qqz"),
        ),
        ("data", b"\0\xff\x07", None),
        ("LICENSE", b"All rights", None),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("write");
        let mut ctx = test_ctx();
        let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
        ex.app_index = opener_index();
        ex.choose_program_for(&path, None, &mut ctx);
        let Some(crate::dialogs::Dialog::ChooseProgram(c)) = ex.dialog() else {
            panic!("Open With is up for {name}");
        };
        assert_eq!(c.mime.as_deref(), mime, "{name}");
        assert_eq!(c.ow.always.enabled, mime.is_some(), "{name}");
        assert_eq!(c.ow.target == Target::Untyped, mime.is_none(), "{name}");
        let picked = c.ow.chosen().map(|p| p.name.as_str());
        let text = (name == "LICENSE").then_some("Opener");
        assert_eq!(picked, text, "{name}: its contents still pick the program");
    }
}

/// An AppImage in the folder, and what opens plain text and `.scad` files in it.
fn appimage_in(dir: &std::path::Path) -> (PathBuf, reprisefs::apps::AppEntry) {
    use std::os::unix::fs::PermissionsExt;
    let image = dir.join("cad.AppImage");
    std::fs::write(&image, b"\x7fELF").expect("write");
    std::fs::set_permissions(&image, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let entry = reprisefs::appimage::entry_path(&image).expect("a data home");
    let id = entry.file_name().unwrap().to_string_lossy();
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=CAD\nMimeType=text/plain;\nExec=xdg-open {}\n",
        image.display()
    );
    let app = reprisefs::apps::parse_desktop(&text, &id.parse().expect("an id"));
    (image, app.expect("an entry"))
}

/// The AppImage's question is up over `docs`; Run hands them to it.
fn asks_then_opens(ex: &mut Explorer, image: &std::path::Path, docs: &[&PathBuf], ctx: &mut Ctx) {
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the AppImage's question is up");
    };
    assert!(c.text.contains("cad.AppImage"), "{}", c.text);
    assert_eq!(c.paths[0], image);
    assert_eq!(c.paths[1..].iter().collect::<Vec<_>>(), docs);
    let question = c.script.clone().expect("a run question").1;
    let docs = c.paths[1..].to_vec();
    ex.dismiss_up(ctx);
    assert!(ex.launches.is_empty(), "Cancel starts nothing");
    ex.open_in_image(image.into(), docs.clone(), question.answered(), ctx);
    let Some(Launch::Run(_, argv, ..)) = ex.launches.pop_back() else {
        panic!("the AppImage starts");
    };
    assert_eq!(argv[0], image);
    assert_eq!(argv[1..], docs);
}

/// An AppImage asks its own question wherever a file opens in it: as the default program, for Edit,
/// picked in Open With, and found with Browse.
#[test]
fn a_file_opens_in_an_appimage_once_its_question_is_answered() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let note = dir.path().join("a-note.txt");
    std::fs::write(&note, "cube(1);").expect("write");
    let (image, app) = appimage_in(dir.path());
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = vec![app.clone()].into();
    let at = ex.index_of(&note).expect("listed");
    ex.sv.selection.set_only(Some(at));
    let recent = || {
        let xbel = reprisefs::recent::xbel_path().expect("a data home");
        std::fs::read_to_string(xbel).is_ok_and(|t| t.contains("a-note.txt"))
    };

    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty(), "{reply:?}");
    assert!(!recent(), "not before the answer");
    asks_then_opens(&mut ex, &image, &[&note], &mut ctx);
    assert!(recent(), "in the recent files once it runs");

    let reply = ex.edit_selected(&mut ctx);
    assert!(reply.spawn.is_empty(), "{reply:?}");
    asks_then_opens(&mut ex, &image, &[&note], &mut ctx);

    for id in [app.id.to_string(), image.display().to_string()] {
        ex.choose_program_for(&note, None, &mut ctx);
        let Some(crate::dialogs::Dialog::ChooseProgram(c)) = ex.take_up() else {
            panic!("Open With is up");
        };
        let reply = ex.choose_program_ok(*c, id, false, &mut ctx);
        assert!(reply.spawn.is_empty(), "{reply:?}");
        asks_then_opens(&mut ex, &image, &[&note], &mut ctx);
    }
}

/// Opening a program file reads it and runs it on a listing thread: on a dead mount the window
/// goes on at once, a late read asks for the token on its wake, and a run that fails raises its
/// box on the wake after the answer.
#[test]
fn a_program_that_answers_late_raises_its_box_on_a_later_wake() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let p = dir.path().join("b.sh");
    std::fs::write(
        &p,
        b"#!/no/such/shell
",
    )
    .expect("write");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));

    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    assert_eq!(
        ex.open_selected_as(ScriptOpen::Run, &mut ctx),
        Reply::none()
    );
    drop(closed);
    ex.held = None;
    let end = std::time::Instant::now() + LIST_WAIT;
    while ex.wake(&mut ctx).handoffs == 0 {
        assert!(
            std::time::Instant::now() < end,
            "the late read asks for the token"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    assert_eq!(hand(&mut ex, Some("late"), &mut ctx), Reply::none());
    assert!(ex.dialog().is_none(), "no box before the answer");
    drop(closed);
    ex.held = None;
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.take_up().expect("the error box is up") {
        crate::dialogs::Dialog::Message { title, text, .. } => {
            assert_eq!(title, "b.sh");
            assert_eq!(
                text,
                "Cannot run b.sh: The program that runs it was not found."
            );
        }
        _ => panic!("a failed run raises a message box"),
    }
}

#[test]
fn a_file_opened_late_still_opens_when_the_window_closes_first() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "text").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.app_index = opener_index();
    ex.sv.selection.set_only(Some(0));

    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    assert_eq!(ex.open_selected(&mut ctx), Reply::none());
    assert!(!ex.close(&mut ctx).quit, "the window waits for the opening");

    drop(closed);
    ex.held = None;
    let mut spawned = false;
    for _ in 0..500 {
        let r = ex.wake(&mut ctx);
        spawned |= opens(&r, &p);
        if r.quit {
            assert!(spawned, "the file opens before the window quits");
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the window quits once the opening answers");
}

#[test]
fn a_file_opened_late_opens_when_another_answer_lands_in_the_same_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let p = dir.path().join("a.txt");
    std::fs::write(&p, "text").expect("write");
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).expect("mkdir");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.app_index = opener_index();
    let at = ex
        .items
        .iter()
        .position(|it| it.path == p)
        .expect("a.txt listed");
    ex.sv.selection.set_only(Some(at));

    let gate = Arc::new(std::sync::RwLock::new(()));
    let closed = gate.write().expect("lock");
    ex.held = Some(gate.clone());
    assert_eq!(ex.open_selected(&mut ctx), Reply::none());
    ex.held = None;
    let typed = gate.clone();
    let reply = ex.navigate(
        &sub.display().to_string(),
        move |d| {
            drop(typed.read());
            d.is_dir()
        },
        &mut ctx,
    );
    assert_eq!(reply, Reply::none());

    drop(closed);
    // Both answers land before the wake that takes them.
    std::thread::sleep(std::time::Duration::from_millis(500));
    let mut spawned = false;
    for _ in 0..500 {
        spawned |= opens(&ex.wake(&mut ctx), &p);
        if ex.place != here && spawned {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(ex.place, Place::Folder(sub));
    assert!(spawned, "the file opens in its program");
}

/// Opening a disk image asks before it is mounted; the menu's Mount row is the answer itself.
#[test]
fn opening_a_disk_image_asks_before_mounting_it() {
    use reprisekit::controls::{dlgtemplate::BUTTON_IDS, form::Event};
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("stick.img"), b"image").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.items[0].mime = Some("application/x-raw-disk-image".into());
    ex.sv.selection.set_only(Some(0));
    let mounting = |ex: &crate::Explorer| match ex.dialog() {
        Some(crate::dialogs::Dialog::Message { title, .. }) => title == "Could not mount stick.img",
        _ => false,
    };

    ex.open_selected(&mut ctx);
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Confirm(c)) => {
            assert_eq!(c.title, "Mount Disk Image");
            assert_eq!(c.buttons(), ["&Mount", "Cancel"]);
        }
        _ => panic!("the question is up before any mount"),
    }
    ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(ex.dialog().is_none(), "Cancel, the default, mounts nothing");

    ex.open_selected(&mut ctx);
    ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert!(mounting(&ex), "Mount mounts it (here with no UDisks2)");
    ex.take_up();

    ex.run(crate::commands::Command::MountImage, &mut ctx);
    assert!(mounting(&ex), "the Mount row mounts unasked");
}

#[test]
fn a_disk_image_being_mounted_says_so_until_it_is_done() {
    let Some(bus) = reprisebus::testbus::bus() else {
        return;
    };
    // No UDisks2 on this bus, so the mount fails.
    let client = zbus::block_on(async {
        zbus::connection::Builder::address(bus.1.as_str())
            .build()
            .await
            .expect("the client")
    });
    let dir = tempfile::tempdir().expect("a temp dir");
    let image = dir.path().join("stick.img");
    std::fs::write(&image, b"image").expect("write");
    let mut ctx = super::shell::glass(false);
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.udisks = Some(reprisefs::udisks::Udisks::on(client));
    ex.sv.selection.set_only(Some(0));
    ex.mount_image_at(image, &mut ctx);
    assert_eq!(ex.status.panels[0].text, "Mounting stick.img...");
    assert_eq!(ex.details.facts.subtitle, "Mounting stick.img...");
    wake_until(&mut ex, &mut ctx, |ex| ex.jobs_pending == 0);
    assert!(ex.dialog().is_some(), "the box saying why");
    assert_ne!(ex.status.panels[0].text, "Mounting stick.img...");
    assert_ne!(ex.details.facts.subtitle, "Mounting stick.img...");
}

/// A picture opens in the Image Viewer with the window's sort, so the viewer's Next and Previous
/// walk the folder in the window's order; another program gets the file alone.
#[test]
fn a_picture_opens_in_the_image_viewer_with_the_windows_sort() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let photo = dir.path().join("a.png");
    std::fs::write(&photo, b"\x89PNG\r\n\x1a\n").expect("write");
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let modified = (ex.sv.fields.iter())
        .position(|f| *f == Field::Modified)
        .expect("a Date Modified column");
    ex.sv.sort = Some((modified, false));
    let open = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.sv.selection.set_only(Some(0));
        ex.open_selected_as(ScriptOpen::Terminal, ctx).spawn
    };
    let viewer = "[Desktop Entry]\nType=Application\nName=Image Viewer\n\
                  Exec=reprise-imageviewer %f\nMimeType=image/png;\n";
    let viewer =
        reprisefs::apps::parse_desktop(viewer, &"reprise-imageviewer.desktop".parse().unwrap())
            .expect("an entry");
    ex.app_index = vec![viewer].into();
    let spawn = open(&mut ex, &mut ctx);
    let tail: Vec<std::ffi::OsString> = vec![photo.clone().into(), "--sort=modified:desc".into()];
    assert!(spawn[0].ends_with(&tail), "{spawn:?}");

    let deep = dir.path().join("week 1/b.png");
    std::fs::create_dir(dir.path().join("week 1")).expect("mkdir");
    std::fs::write(&deep, b"\x89PNG\r\n\x1a\n").expect("write");
    std::fs::write(dir.path().join("c.txt"), "").expect("write");
    ex.search_run = |q, _| {
        let found = ["a.png", "week 1/b.png", "c.txt"];
        Some(found.map(|n| q.root.join(n)).to_vec())
    };
    ex.search_focus();
    let typed = |sym: u32, text: Option<&str>| {
        Event::Key(repriseapp::KeyInput {
            sym,
            utf8: text.map(String::from),
            mods: repriseapp::Mods::default(),
            edit: reprisekit::textedit::key_for(sym, false, false, text),
        })
    };
    ex.event(MAIN, typed(u32::from('p'), Some("p")), &mut ctx);
    ex.event(MAIN, typed(keysym::RETURN, None), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    let at = (ex.items.iter().position(|it| it.path == deep)).expect("found");
    ex.sv.selection.set_only(Some(at));
    let spawn = ex.open_selected_as(ScriptOpen::Terminal, &mut ctx).spawn;
    let (named, found) = spawn[0].split_at(spawn[0].len() - 3);
    assert!(
        named.ends_with(&[deep.clone().into_os_string()]),
        "{spawn:?}"
    );
    let mut pictures: Vec<_> = found[1..].to_vec();
    pictures.sort();
    assert_eq!(found[0], "--found");
    assert_eq!(pictures, [photo.clone().into_os_string(), deep.into()]);
    ex.end_search(&mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| {
        ex.search.shown().is_none() && ex.items.iter().any(|it| it.path == photo)
    });
    let at = (ex.items.iter().position(|it| it.path == photo)).expect("listed");
    let open = |ex: &mut Explorer, ctx: &mut Ctx| {
        ex.sv.selection.set_only(Some(at));
        ex.open_selected_as(ScriptOpen::Terminal, ctx).spawn
    };

    let own = "[Desktop Entry]\nType=Application\nName=Image Viewer\n\
               Exec=other-viewer %f\nMimeType=image/png;\n";
    let own = reprisefs::apps::parse_desktop(own, &"reprise-imageviewer.desktop".parse().unwrap())
        .expect("an entry");
    ex.app_index = vec![own].into();
    let spawn = open(&mut ex, &mut ctx);
    assert_eq!(
        spawn[0].last(),
        Some(&photo.clone().into_os_string()),
        "an entry of that name running another program: {spawn:?}"
    );

    ex.app_index = opener_index();
    let spawn = open(&mut ex, &mut ctx);
    assert_eq!(spawn[0].last(), Some(&photo.into_os_string()), "{spawn:?}");
}

#[test]
fn a_bus_entry_opens_a_file_after_its_token_by_exec_when_no_instance_takes_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("a temp dir");
    let (part, ran) = (dir.path().join("part"), dir.path().join("ran"));
    let editor = dir.path().join("editor");
    let script = format!(
        "#!/bin/sh\nprintf '%s %s' \"$XDG_ACTIVATION_TOKEN\" \"$1\" >'{}' && mv '{}' '{}'\n",
        part.display(),
        part.display(),
        ran.display()
    );
    std::fs::write(&editor, script).expect("write");
    std::fs::set_permissions(&editor, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let file = dir.path().join("a b.txt");
    std::fs::write(&file, "").expect("write");
    let entry = |dbus: &str| {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Editor\nExec={} %U\n{dbus}\n",
            editor.display()
        );
        reprisefs::apps::parse_desktop(&text, &"org.example.Editor.desktop".parse().unwrap())
            .expect("an entry")
    };
    let mut ctx = test_ctx();
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let open = |ex: &mut Explorer, e: &reprisefs::apps::AppEntry| {
        ex.app_index = vec![e.clone()].into();
        let argv = reprisefs::apps::open_argv(e, "foot", &file).expect("an argv");
        ex.start_app(vec![argv], Some(e.id.app_id()), None, &e.name)
    };

    let reply = open(&mut ex, &entry("DBusActivatable=true"));
    assert!(reply.spawn.is_empty(), "started by Explorer");
    assert_eq!(reply.handoffs, 1, "a token is asked for");
    hand(&mut ex, Some("tok"), &mut ctx);
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !ran.exists() {
        assert!(std::time::Instant::now() < end, "the editor ran");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let uri = format!("file://{}", reprisefs::trash::percent_encode(&file));
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), format!("tok {uri}"));

    let reply = open(&mut ex, &entry(""));
    assert_eq!(reply.spawn.len(), 1, "the host starts it");
    assert_eq!(reply.handoffs, 0);
}
