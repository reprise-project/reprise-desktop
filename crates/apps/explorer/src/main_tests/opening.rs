use super::*;
use reprisebus::testsession::TestDir as _;
use reprisekit::controls::dlgtemplate::BUTTON_IDS;
use std::os::unix::fs::PermissionsExt;

#[test]
fn opening_an_executable_script_runs_it_in_its_folder_with_its_token() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let put = |name: &str, bytes: &[u8], mode: u32| {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).expect("write");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).expect("chmod");
        p
    };
    let tells = "printf %s \"$XDG_ACTIVATION_TOKEN\" >part && mv part ran";
    reprisebus::testbus::script(dir.path(), "a.sh", tells);
    put("b.sh", b"#!/no/such/shell\n", 0o755);
    let photo = put("c.png", b"\x89PNG\r\n\x1a\n", 0o755);
    let plain = put("d.sh", b"#!/bin/sh\ntouch ran\n", 0o644);
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.app_index = opener_index();
    let names: Vec<&str> = ex.sv.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["a.sh", "b.sh", "c.png", "d.sh"]);
    let open_as = |i: usize, how, ex: &mut Explorer, ctx: &mut Ctx| {
        ex.sv.selection.set_only(Some(i));
        ex.open_selected_as(how, ctx)
    };
    let marker = dir.path().join("ran");
    let ran = || {
        until("the script ran in its folder", || marker.exists());
        let token = std::fs::read_to_string(&marker).unwrap();
        std::fs::remove_file(&marker).unwrap();
        token
    };

    let reply = open_as(0, ScriptOpen::Run, &mut ex, &mut ctx);
    assert!(reply.spawn.is_empty(), "run, not opened");
    assert_eq!(reply.handoffs, 1, "a token is asked for");
    assert_eq!(ex.launches.len(), 1);
    assert!(!marker.exists());
    hand(&mut ex, Some("run"), &mut ctx);
    assert_eq!(ran(), "run");
    assert!(ex.dialog().is_none());
    let open =
        |i: usize, ex: &mut Explorer, ctx: &mut Ctx| open_as(i, ScriptOpen::Terminal, ex, ctx);
    assert!(open(0, &mut ex, &mut ctx).spawn.is_empty(), "run, not opened");
    hand(&mut ex, Some("in a terminal"), &mut ctx);
    assert_eq!(ran(), "in a terminal");
    assert!(ex.dialog().is_none());
    let state = super::scratch();
    let term_argv = std::fs::read_to_string(state.join("term-argv")).expect("the terminal ran");
    let a_sh = dir.path().join("a.sh");
    let term_argv: Vec<&str> = term_argv.lines().collect();
    assert_eq!(term_argv[..3], ["-e", "/bin/sh", "-c"], "the config's terminal keeps it open");
    let [title, _ended, _ask, script] = term_argv[term_argv.len() - 4..] else {
        unreachable!("four of them");
    };
    assert_eq!((title, script), ("a.sh", a_sh.to_str().unwrap()));

    open(1, &mut ex, &mut ctx);
    hand(&mut ex, Some("b"), &mut ctx);
    match ex.take_up().expect("the error box is up") {
        crate::dialogs::Dialog::Message { title, text, .. } => {
            assert_eq!(title, "b.sh");
            assert_eq!(text, "Cannot run b.sh: The program that runs it was not found.");
        }
        _ => panic!("a failed run raises a message box"),
    }

    for (i, path) in [(2, photo), (3, plain)] {
        let reply = open(i, &mut ex, &mut ctx);
        assert_eq!(reply.spawn.len(), 1);
        assert_eq!(reply.spawn[0].last(), Some(&path.into_os_string()), "opened");
        assert_eq!(reply.handoffs, 0, "the host asks for the opener's token");
    }
}

#[test]
fn the_script_question_fits_its_button_labels() {
    use reprisekit::controls::dlgtemplate;
    const FOCUS_INSET: i32 = 4;
    let (mut ctx, mut ex) = folder_window(std::env::temp_dir());
    let path = std::path::Path::new("/tmp/a.sh");
    let asked = reprisefs::program::Question::new(path, reprisefs::program::Asked::Script);
    ex.ask_run(path, Vec::new(), ScriptOpen::Run, asked, &mut ctx);
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the script question is up");
    };
    let over = reprisekit::interfaces::overflows(|_, theme, text| {
        let px = theme.fonts.size_px;
        let lay = c.layout(text, px, theme.text, 0);
        let form = dlgtemplate::form(&lay, None, None, &c.buttons(), 0);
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
    let mounts = |admin: bool| {
        let (mut ctx, mut ex) = folder_window(std::env::temp_dir());
        ex.admin = admin.into();
        ex.ask_mount_image("/tmp/a.iso".into(), &mut ctx);
        let form = ex.box_form(ctx.size).expect("the mount question's form");
        BUTTON_IDS[..2].iter().map(|id| form.item(id).expect("a button").shield).collect::<Vec<_>>()
    };
    assert_eq!(mounts(false), [true, false], "Mount wears it, Cancel does not");
    assert_eq!(mounts(true), [false, false]);
}

#[test]
fn opening_a_script_that_may_not_run_opens_notepad() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let script = dir.file("a.txt", b"#!/bin/sh\n");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let mut apps = opener_index().to_vec();
    let text = "[Desktop Entry]\nType=Application\nName=Notepad\nExec=reprise-notepad %f\n";
    let id = "reprise-notepad.desktop".parse().unwrap();
    apps.push(reprisefs::apps::parse_desktop(text, &id).expect("an entry"));
    ex.app_index = apps.into();
    ex.sv.selection.set_only(Some(0));
    let reply = ex.open_selected(&mut ctx);
    assert!(ex.dialog().is_none());
    let argv = ["reprise-notepad".into(), script.into_os_string()];
    assert_eq!(reply.spawn, [argv]);
}

#[test]
fn opening_an_executable_script_asks_before_it_runs() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let script = reprisebus::testbus::script(dir.path(), "a.sh", "touch ran");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let marker = dir.path().join("ran");
    let asked = |ex: &crate::Explorer| match ex.dialog() {
        Some(crate::dialogs::Dialog::Confirm(c)) => {
            assert_eq!(c.title, "Open File");
            assert_eq!(c.buttons(), ["&Run", "Run in &Terminal", "Open in &Notepad", "Cancel"]);
            matches!(c.asks, crate::dialogs::Asks::Run { .. })
        }
        _ => false,
    };

    ex.sv.selection.set_only(Some(0));
    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty() && reply.handoffs == 0);
    assert!(ex.launches.is_empty(), "nor waits to");
    assert!(asked(&ex));

    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[2]), &mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(
        reply.spawn,
        [vec![std::ffi::OsString::from("reprise-notepad"), script.clone().into_os_string()]],
        "Open in Notepad"
    );
    assert!(!marker.exists());

    ex.open_selected(&mut ctx);
    assert!(asked(&ex), "Notepad is not remembered");
    ex.dialog_outcome(Event::Pressed(BUTTON_IDS[3]), &mut ctx);
    assert!(ex.dialog().is_none(), "Cancel closes it");

    ex.open_selected(&mut ctx);
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(ex.dialog().is_none());
    assert_eq!(reply.handoffs, 0, "Enter cancels");

    ex.open_selected(&mut ctx);
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert!(reply.spawn.is_empty(), "Run runs it, not an opener");
    assert_eq!(reply.handoffs, 1, "Run asks for the token");
    hand(&mut ex, Some("run"), &mut ctx);
    until("Run ran the script", || marker.exists());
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

/// Whether the consent box that is up takes the click that gives it the keyboard once it has been
/// up for its wait.
fn counts_the_click_that_raises_it(ex: &mut Explorer) -> bool {
    use repriseapp::Event;
    let (win, shown) = (ex.dialog_win(), std::time::Instant::now());
    let press = super::press_at(5, 5, 0);
    assert!(!ex.box_holds_back(win, &Event::Resized, shown));
    assert!(ex.box_holds_back(win, &press, shown), "a press as it opens");
    let up = shown + reprisekit::controls::form::CONSENT_ARM;
    ex.box_holds_back(win, &Event::Focus(true), up);
    ex.box_holds_back(win, &Event::FocusClick, up);
    !ex.box_holds_back(win, &press, up)
}

#[test]
fn opening_a_launcher_not_allowed_yet_asks_and_allow_launching_launches_what_it_showed() {
    use reprisekit::controls::form::Event;
    use reprisekit::textedit::keysym;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("i22calc.desktop");
    let entry =
        |exec: &str| format!("[Desktop Entry]\nType=Application\nName=I22 Calc\nExec={exec}\n");
    std::fs::write(&path, entry("true")).expect("write");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.selection.set_only(Some(0));
    let open = |ex: &mut Explorer, ctx: &mut Ctx| {
        let reply = ex.open_selected(ctx);
        assert!(reply.spawn.is_empty());
        assert_eq!(
            question(ex).expect("the launcher box is up"),
            ["Allow &Launching", "Open as &Text", "Cancel"]
        );
        assert!(ex.box_form(ctx.size).unwrap().is_consent());
        assert!(counts_the_click_that_raises_it(ex));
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
    let (win, now) = (ex.dialog_win(), std::time::Instant::now());
    ex.box_holds_back(win, &repriseapp::Event::Focus(true), now);
    let enter = repriseapp::Event::Key(key_in(keysym::RETURN));
    assert!(ex.box_holds_back(win, &enter, now), "a key as the box opens is held back");
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[1]), &mut ctx);
    assert_eq!(
        reply.spawn,
        [vec![std::ffi::OsString::from("reprise-notepad"), path.clone().into_os_string()]],
        "Open as Text"
    );

    open(&mut ex, &mut ctx);
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(ex.dialog().is_none() && reply.spawn.is_empty(), "Cancel, the default");

    open(&mut ex, &mut ctx);
    std::fs::write(&path, entry("ruin")).expect("write");
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert!(reply.spawn.is_empty());
    assert!(text(&ex).contains("ruin"), "asked again: {}", text(&ex));
    assert!(
        text(&ex).starts_with("This file changed after Reprise showed it."),
        "the second box says the file changed: {}",
        text(&ex)
    );
    assert!(reprisefs::apps::read_trusted(&path).is_none(), "nothing marked");
    ex.dialog_outcome(Event::Default, &mut ctx);

    std::fs::write(&path, entry("true")).expect("write");
    open(&mut ex, &mut ctx);
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert!(ex.dialog().is_none(), "Allow Launching closes the box");
    assert_eq!(reply.spawn.len(), 1, "Allow Launching launches it");
    let ran = std::path::Path::new(&reply.spawn[0][0]);
    assert!(
        ran.is_absolute() && ran.file_name() == Some("true".as_ref()),
        "the plan's program by its path: {ran:?}"
    );
}

#[test]
fn allow_launching_from_the_item_menu_asks_with_the_launcher_box() {
    use reprisekit::controls::form::Event;
    use reprisekit::controls::menu::MenuItem;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("i22calc.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=I22 Calc\nExec=true\n";
    std::fs::write(&path, text).expect("write");
    dir.file("readme.txt", "x");
    let (mut ctx, mut ex) = folder_window(dir.path());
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
    assert!(reply.spawn.is_empty());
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
    let mut ex = test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(at(&ex));
    assert_eq!(row(&mut ex, &mut ctx), None, "an allowed launcher has no row");
}

#[test]
fn a_launcher_too_long_to_show_whole_offers_open_as_text_and_no_allow_launching() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("long.desktop");
    let exec = format!("true{}", " --flag".repeat(100));
    let text = format!("[Desktop Entry]\nType=Application\nName=Long\nExec={exec}\n");
    std::fs::write(&path, text).expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.selection.set_only(Some(0));

    ex.open_selected(&mut ctx);
    assert_eq!(question(&ex).expect("the launcher box is up"), ["Open as &Text", "Cancel"]);
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Confirm(c)) => {
            assert!(c.text.contains("too long to show"), "{}", c.text)
        }
        _ => unreachable!(),
    }
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert_eq!(
        reply.spawn,
        [vec![std::ffi::OsString::from("reprise-notepad"), path.clone().into_os_string()]],
        "Open as Text"
    );
    assert!(reprisefs::apps::read_trusted(&path).is_none(), "not marked");
}

#[test]
fn a_launcher_box_taller_than_the_screen_scrolls_whole_and_allows_only_once_its_button_shows() {
    use repriseapp::{App as _, Extended as _, KeyInput, Mods};
    use reprisekit::access::{ROOT, Tree, accesskit::Role};
    let dir = tempfile::tempdir().expect("a temp dir");
    let path = dir.path().join("long.desktop");
    let exec = format!("true{}", " --with=something".repeat(30));
    let text = format!("[Desktop Entry]\nType=Application\nName=Long\nExec={exec}\n");
    std::fs::write(&path, text).expect("write");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ctx.text_size = 200;
    ex.follow_forms(&ctx);
    ex.sv.selection.set_only(Some(0));
    ex.open_selected(&mut ctx);
    assert_eq!(question(&ex).expect("the launcher box is up").len(), 3);
    let win = ex.dialog_win();
    let up = std::time::Instant::now().checked_sub(reprisekit::controls::form::CONSENT_ARM);
    ex.box_holds_back(win, &repriseapp::Event::Focus(true), up.expect("half a second of uptime"));
    let mut app = window(ex);
    let bar = ctx.forms().controls().scroll;
    // The narrow one leaves the text less than its template's width.
    for room in [(700, 420), (1018, 400)] {
        repriseapp::set_dialog_room(Some(room));
        let asked = app.children(&ctx).into_iter().find(|c| c.id == win).expect("the box").size;
        assert!(asked.0 + bar <= room.0 && asked.1 > room.1, "{asked:?} in {room:?}");
        ctx.size = (asked.0 + bar, room.1);
        app.event(win, repriseapp::Event::Resized, &mut ctx);
        let form = app.drop_form(win).expect("the box keeps its form").form;
        let fit = form.fit.as_ref().expect("its scroll");
        assert_eq!((fit.offset(), fit.hbar(form)), ((0, 0), None), "{room:?}");
    }
    let mut tree = Tree::window("", ctx.size);
    repriseapp::access_window(&mut app, win, &mut tree, &ctx);
    assert_eq!(tree.get(ROOT).unwrap().role(), Role::AlertDialog);
    assert!(tree.nodes().any(|(_, n)| n.role() == Role::ScrollView));

    let allow = KeyInput::pressed(u32::from(b'l'), Some("l"), Mods::ALT);
    let reply = app.event(win, repriseapp::Event::Key(allow.clone()), &mut ctx);
    assert!(reply.redraw && reply.spawn.is_empty(), "Alt+L shows Allow Launching first");
    let form = app.drop_form(win).expect("the box stays up").form;
    assert!(form.fit.as_ref().unwrap().offset().1 > 0);
    let reply = app.event(win, repriseapp::Event::Key(allow.clone()), &mut ctx);
    assert_eq!(reply, repriseapp::Reply::none(), "held, it does no more");
    app.event(win, repriseapp::Event::KeyUp(allow), &mut ctx);
    // As the host does for a wheel that the form left.
    let wheel = |app: &mut crate::Lazy, rows| {
        let form = app.drop_form(win).expect("the box stays up").form;
        form.with_fit(|fit, form| fit.wheel(form, rows));
        form.rect(BUTTON_IDS[0]).expect("Allow Launching")
    };
    for (rows, starts) in [(-9, 0), (0, 1)] {
        let r = wheel(&mut app, 100);
        app.event(win, super::press_at(r.x + 9, r.y + 9, 0), &mut ctx);
        wheel(&mut app, rows);
        let reply = app.event(win, super::release_at(r.x + 9, r.y + 9), &mut ctx);
        assert_eq!(reply.spawn.len(), starts, "let go after {rows} rows");
    }
    repriseapp::set_dialog_room(None);
}

#[test]
fn a_held_letter_on_a_run_question_taller_than_the_screen_acts_once() {
    use repriseapp::{App as _, KeyInput};
    let (mut ctx, mut ex) = folder_window(std::env::temp_dir());
    ctx.text_size = 200;
    ex.follow_forms(&ctx);
    let path = std::path::PathBuf::from(format!("/tmp/{}.sh", "long name ".repeat(24)));
    let asked = reprisefs::program::Question::new(&path, reprisefs::program::Asked::Script);
    ex.ask_run(&path, Vec::new(), ScriptOpen::Run, asked, &mut ctx);
    let win = ex.dialog_win();
    let mut app = window(ex);
    repriseapp::set_dialog_room(Some((700, 260)));
    ctx.size = (700, 260);
    app.event(win, repriseapp::Event::Resized, &mut ctx);
    let run = KeyInput::pressed(u32::from(b'r'), Some("r"), Default::default());
    assert!(app.event(win, repriseapp::Event::Key(run.clone()), &mut ctx).redraw, "it scrolls");
    let again = app.event(win, repriseapp::Event::Key(run), &mut ctx);
    assert_eq!(again, repriseapp::Reply::none(), "held, it does no more");
    repriseapp::set_dialog_room(None);
}

fn question(ex: &crate::Explorer) -> Option<Vec<String>> {
    match ex.dialog() {
        Some(crate::dialogs::Dialog::Confirm(c))
            if matches!(
                c.asks,
                crate::dialogs::Asks::Run { .. } | crate::dialogs::Asks::Launcher { .. }
            ) =>
        {
            assert_eq!(c.title, "Open File");
            Some(c.buttons())
        }
        _ => None,
    }
}

#[test]
fn opening_an_elf_file_asks_run_or_cancel() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let elf = dir.file("invoice.pdf", b"\x7fELF\x02\x01\x01\0");
    std::fs::set_permissions(&elf, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.selection.set_only(Some(0));

    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty());
    assert_eq!(question(&ex).expect("the question is up"), ["&Run", "Cancel"]);
    ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(ex.dialog().is_none(), "Cancel, the default, closes it");

    ex.open_selected(&mut ctx);
    ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    hand(&mut ex, Some("run"), &mut ctx);
    match ex.take_up() {
        Some(crate::dialogs::Dialog::Message { text, .. }) => {
            assert_eq!(text, "Cannot run invoice.pdf: It is not a program this computer can run.")
        }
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
        reprisebus::testbus::script(bin, "opener", "").display()
    );
    let entry = reprisefs::apps::parse_desktop(&text, &"opener.desktop".parse().unwrap());
    ex.app_index = vec![entry.expect("an entry")].into();
    ex
}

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
    for (name, bytes) in [("a.txt", &b"a"[..]), ("setup.exe", b"MZ\x90\0"), ("z.txt", b"z")] {
        std::fs::write(dir.path().join(name), bytes).expect("write");
    }
    let mut ctx = test_ctx();
    let bin = tempfile::tempdir().expect("a temp dir");
    let mut ex = explorer_with_opener(dir.path(), bin.path(), &mut ctx);
    ex.sv.selection.set = (0..3).collect();

    let reply = ex.open_selected(&mut ctx);
    assert!(question(&ex).is_some());
    assert!(reply.spawn.is_empty());
    ex.dialog_outcome(Event::Default, &mut ctx);
    let reply = ex.event(repriseapp::MAIN, repriseapp::Event::Wake, &mut ctx);
    assert_eq!(opened_names(&reply), ["a.txt", "z.txt"]);
    assert!(!ex.busy());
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
    let mut open = |ex: &mut crate::Explorer, rows: &[usize]| {
        ex.sv.selection.set = rows.iter().copied().collect();
        opened_names(&ex.open_selected(&mut ctx))
    };
    let _shut = Held::reads(&mut ex);
    assert!(open(&mut ex, &[2]).is_empty(), "dead.txt does not answer");
    ex.held = None;
    assert_eq!(open(&mut ex, &[0, 1]), ["a.txt", "b.txt"]);

    ex.action_deadline = std::time::Duration::from_millis(20);
    assert!(open(&mut ex, &[1, 2]).is_empty(), "b.txt waits for it");
    assert_eq!(open(&mut ex, &[3]), ["z.txt"], "another opens at once");
    let mut opened = Vec::new();
    until("b.txt opens", || {
        opened = opened_names(&ex.event(MAIN, Event::Wake, &mut ctx));
        !opened.is_empty()
    });
    assert!(opened.contains(&"b.txt".to_string()), "{opened:?}");
}

#[test]
fn files_on_a_share_that_does_not_answer_raise_one_box_which_holds_back_no_other_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    for name in ["a.txt", "dead.txt", "silent.txt"] {
        dir.file(name, name);
    }
    let mut ctx = test_ctx();
    let bin = tempfile::tempdir().expect("a temp dir");
    let mut ex = explorer_with_opener(dir.path(), bin.path(), &mut ctx);
    ex.action_deadline = std::time::Duration::from_millis(20);
    let _shut = Held::reads(&mut ex);
    let slow = crate::Launch::Terminal(vec!["true".into()], bin.path().into(), None, "True".into());
    ex.launches.push_back(slow);
    hand(&mut ex, None, &mut ctx);
    for row in [1, 2] {
        ex.sv.selection.set_only(Some(row));
        ex.open_selected(&mut ctx);
    }
    ex.held = None;
    ex.action_deadline *= 10;
    ex.sv.selection.set = [0, 1].into();
    assert_eq!(ex.open_selected(&mut ctx).spawn.len(), 0, "a.txt waits for dead.txt");
    until("a.txt opens", || {
        opened_names(&ex.event(MAIN, Event::Wake, &mut ctx)).contains(&"a.txt".to_string())
    });

    let Some(crate::dialogs::Dialog::Message { title, text, .. }) = ex.dialog() else {
        panic!("a box says so")
    };
    let said = (title.as_str(), &**text);
    assert_eq!(said, ("dead.txt", "The location is not responding."));
    ex.dismiss_up(&mut ctx);
    ex.event(MAIN, Event::Wake, &mut ctx);
    assert!(ex.dialog().is_none(), "one box for both");
}

#[test]
fn opening_a_runnable_type_asks_before_its_program_opens_it() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let exe = dir.file("setup.exe", b"MZ\x90\0");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse(["50:application/x-msdownload:*.exe\n"]));
    let bin = tempfile::tempdir().expect("a temp dir");
    let opener = reprisebus::testbus::script(bin.path(), "opener", "");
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
    assert!(reply.spawn.is_empty());
    assert_eq!(question(&ex).expect("the question is up"), ["&Run", "Cancel"]);
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(reply.spawn.is_empty() && ex.dialog().is_none(), "Cancel, the default, opens nothing");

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
            assert!(text.contains("setup.exe") && text.contains("changed"), "{text}")
        }
        other => panic!("no box: {:?}", other.is_some()),
    }
    ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(!ran.exists());

    run(&mut ex, &mut ctx);
    hand(&mut ex, Some("run"), &mut ctx);
    until("its program opens it", || ran.exists());
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), exe.to_string_lossy());
}

#[test]
fn opening_a_runnable_type_no_program_takes_asks_open_with() {
    for name in ["setup.pif", "invoice"] {
        let dir = tempfile::tempdir().expect("a temp dir");
        std::fs::write(dir.path().join(name), b"MZ\x90\0").expect("write");
        let (mut ctx, mut ex) = folder_window(dir.path());
        ex.globs = Arc::new(reprisefs::apps::MimeDb::parse([
            "50:application/x-wine-extension-pif:*.pif\n",
        ]));
        ex.app_index = opener_index();
        ex.sv.selection.set_only(Some(0));
        let reply = ex.open_selected(&mut ctx);
        assert!(reply.spawn.is_empty(), "{name}: nothing runs");
        assert!(matches!(ex.dialog(), Some(crate::dialogs::Dialog::ChooseProgram(_))), "{name}");
    }
}

#[test]
fn an_answer_starts_only_the_file_the_box_showed() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let tool = dir.path().join("tool");
    let put = |bytes: &[u8], mode| {
        let new = dir.file(".new", bytes);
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
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.globs =
        Arc::new(reprisefs::apps::MimeDb::parse(["60:application/vnd.appimage:*.AppImage\n"]));
    let added =
        || Some(reprisefs::appimage::Added { name: "Tool".into(), folder: "Office".into() });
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
        matches!(ex.dialog(), Some(crate::dialogs::Dialog::Message { warning: true, .. })),
        "no status bar to say it in, and no error"
    );

    let (mut ctx, mut ex) = window_at(glass(false), Place::Folder(dir.path().to_path_buf()));
    ex.globs =
        Arc::new(reprisefs::apps::MimeDb::parse(["60:application/vnd.appimage:*.AppImage\n"]));
    ex.settings.status_bar = true;
    ex.sv.selection.set_only(Some(0));
    assert_eq!(ex.lone_startable().as_ref(), Some(&path));
    ex.start_menu_changed(path, added(), &mut ctx);
    assert!(ex.dialog().is_some(), "Glass draws no status bar");
}

#[test]
fn a_downloaded_program_runs_once_allow_and_run_gives_it_the_execute_bit() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let runs = "touch part && mv part ran";
    let tool = reprisebus::testbus::script(dir.path(), "tool.AppImage", runs);
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    let mode = || std::fs::metadata(&tool).expect("stat").permissions().mode() & 0o777;
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.globs =
        Arc::new(reprisefs::apps::MimeDb::parse(["60:application/vnd.appimage:*.AppImage\n"]));
    ex.app_index = opener_index();
    ex.sv.selection.set_only(Some(0));

    ex.open_selected(&mut ctx);
    assert_eq!(question(&ex).expect("the question is up"), ["&Allow and Run", "Cancel"]);
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up");
    };
    assert!(c.text.contains("\"tool.AppImage\""), "{}", c.text);
    let form = ex.box_form((400, 200)).expect("a form");
    assert!(form.is_consent(), "the permission lasts");
    assert!(counts_the_click_that_raises_it(&mut ex));
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(reply.handoffs == 0 && ex.dialog().is_none(), "Enter cancels");
    assert_eq!(mode(), 0o644, "Cancel leaves the file as it was");

    ex.open_selected(&mut ctx);
    let reply = ex.dialog_outcome(Event::Pressed(BUTTON_IDS[0]), &mut ctx);
    assert_eq!(mode(), 0o744);
    assert_eq!(reply.handoffs, 1, "it runs once its token is in");
    hand(&mut ex, Some("run"), &mut ctx);
    until("it ran in its folder", || dir.path().join("ran").exists());
}

#[test]
fn opening_a_file_whose_program_is_a_wine_association_asks_and_enter_cancels() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    let js = dir.file("x.js", b"plain");
    let index = |id: &str, exec: &str| -> AppIndex {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=E\nExec={exec}\nMimeType=text/javascript;\n"
        );
        vec![reprisefs::apps::parse_desktop(&text, &id.parse().unwrap()).expect("an entry")].into()
    };
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.globs = Arc::new(reprisefs::apps::MimeDb::parse(["50:text/javascript:*.js\n"]));
    ex.app_index = index("wine-extension-js.desktop", "wine start /ProgIDOpen JSFile %f");
    ex.sv.selection.set_only(Some(0));

    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty());
    assert_eq!(question(&ex).expect("the question is up"), ["&Run", "Cancel"]);
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the question is up");
    };
    assert_eq!(c.default_button(), 1, "Cancel is the default");
    let reply = ex.dialog_outcome(Event::Default, &mut ctx);
    assert!(reply.spawn.is_empty() && reply.handoffs == 0 && ex.dialog().is_none());

    ex.app_index = index("pad.desktop", "pad %f");
    let reply = ex.open_selected(&mut ctx);
    assert!(question(&ex).is_none(), "an editor opens it unasked");
    assert_eq!(reply.spawn.len(), 1);
    assert_eq!(reply.spawn[0].last(), Some(&js.into_os_string()));
}

#[test]
fn opening_a_file_no_program_takes_asks_open_with() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let data = dir.file("data.qqz", [0u8, 0xff, 7, 0x80]);
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.app_index = opener_index();
    ex.sv.selection.set_only(Some(0));

    let reply = ex.open_selected(&mut ctx);
    assert!(reply.spawn.is_empty(), "nothing runs: {reply:?}");
    match ex.dialog() {
        Some(crate::dialogs::Dialog::ChooseProgram(c)) => {
            assert_eq!(c.path, data);
            assert!(!c.ow.always.on);
        }
        _ => panic!("Open With is up"),
    }
}

#[test]
fn always_use_goes_by_the_name_and_is_greyed_for_one_that_tells_nothing() {
    use reprisekit::controls::openwith::Target;
    let dir = tempfile::tempdir().expect("a temp dir");
    for (name, bytes, mime) in [
        ("data.QQZ", &b"\0\xff\x07"[..], Some("application/x-extension-qqz")),
        ("data", b"\0\xff\x07", None),
        ("LICENSE", b"All rights", None),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("write");
        let (mut ctx, mut ex) = folder_window(dir.path());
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
    let image = dir.file("cad.AppImage", b"\x7fELF");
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

fn asks_then_opens(ex: &mut Explorer, image: &std::path::Path, docs: &[&PathBuf], ctx: &mut Ctx) {
    let Some(crate::dialogs::Dialog::Confirm(c)) = ex.dialog() else {
        panic!("the AppImage's question is up");
    };
    assert!(c.text.contains("cad.AppImage"), "{}", c.text);
    let crate::dialogs::Asks::Run { path, docs: asked, question, .. } = &c.asks else {
        panic!("a run question");
    };
    assert_eq!(path, image);
    assert_eq!(asked.iter().collect::<Vec<_>>(), docs);
    let (question, docs) = (question.clone(), asked.clone());
    ex.dismiss_up(ctx);
    assert!(ex.launches.is_empty(), "Cancel starts nothing");
    ex.open_in_image(image.into(), docs.clone(), question.answered(), ctx);
    let Some(Launch::Run(_, argv, ..)) = ex.launches.pop_back() else {
        panic!("the AppImage starts");
    };
    assert_eq!(argv[0], image);
    assert_eq!(argv[1..], docs);
}

#[test]
fn a_file_opens_in_an_appimage_once_its_question_is_answered() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let note = dir.file("a-note.txt", "cube(1);");
    let (image, app) = appimage_in(dir.path());
    let (mut ctx, mut ex) = folder_window(dir.path());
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

#[test]
fn a_program_that_answers_late_raises_its_box_on_a_later_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let p = dir.file(
        "b.sh",
        b"#!/no/such/shell
",
    );
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.sv.selection.set_only(Some(0));

    let closed = Held::reads(&mut ex);
    assert_eq!(ex.open_selected_as(ScriptOpen::Run, &mut ctx), Reply::none());
    closed.let_go(&mut ex);
    until("the late read asks for the token", || ex.wake(&mut ctx).handoffs != 0);

    let closed = Held::reads(&mut ex);
    assert_eq!(hand(&mut ex, Some("late"), &mut ctx), Reply::none());
    assert!(ex.dialog().is_none());
    closed.let_go(&mut ex);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    match ex.take_up().expect("the error box is up") {
        crate::dialogs::Dialog::Message { title, text, .. } => {
            assert_eq!(title, "b.sh");
            assert_eq!(text, "Cannot run b.sh: The program that runs it was not found.");
        }
        _ => panic!("a failed run raises a message box"),
    }
}

#[test]
fn a_late_question_of_a_process_without_a_window_comes_up_and_a_failed_start_names_the_program() {
    let (dir, bin) = (tempfile::tempdir().expect("a dir"), tempfile::tempdir().expect("a dir"));
    for name in ["letter.txt", "setup.exe"] {
        std::fs::write(dir.path().join(name), "x").expect("write");
    }
    let mut ctx = test_ctx();
    let mut ex = explorer_with_opener(dir.path(), bin.path(), &mut ctx);
    ex.alone = true;
    ex.select_paths(&[dir.path().join("setup.exe")]);
    let closed = Held::reads(&mut ex);
    assert_eq!(ex.open_selected(&mut ctx), Reply::none());
    closed.let_go(&mut ex);
    until("the question comes up", || {
        let raised = ex.wake(&mut ctx).raise;
        raised.is_some() && raised == Some(ex.dialog_win())
    });
    ex.take_up();

    bin.file("opener", "#!/no/such/shell\n");
    ex.select_paths(&[dir.path().join("letter.txt")]);
    assert_eq!(ex.open_selected(&mut ctx).handoffs, 1);
    hand(&mut ex, Some("letter"), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.dialog().is_some());
    let Some(crate::dialogs::Dialog::Message { title, .. }) = ex.take_up() else {
        panic!("a failed start raises a message box");
    };
    assert_eq!(title, "Opener");
}

#[test]
fn a_file_opened_late_still_opens_when_the_window_closes_first() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let p = dir.file("a.txt", "text");
    let (mut ctx, mut ex) = folder_window(dir.path());
    ex.app_index = opener_index();
    ex.sv.selection.set_only(Some(0));

    let closed = Held::reads(&mut ex);
    assert_eq!(ex.open_selected(&mut ctx), Reply::none());
    assert!(!ex.close(&mut ctx).quit, "the window waits for the opening");

    closed.let_go(&mut ex);
    let mut spawned = false;
    until("the window quits once the opening answers", || {
        let r = ex.wake(&mut ctx);
        spawned |= opens(&r, &p);
        r.quit
    });
    assert!(spawned);
}

#[test]
fn a_file_opened_late_opens_when_another_answer_lands_in_the_same_wake() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let p = dir.file("a.txt", "text");
    let sub = dir.folder("sub");
    let mut ctx = test_ctx();
    let here = Place::Folder(dir.path().to_path_buf());
    let mut ex = test_explorer(here.clone(), &mut ctx);
    ex.app_index = opener_index();
    let at = ex.items.iter().position(|it| it.path == p).expect("a.txt listed");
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
    until("the file opens in its program and the window goes to the folder", || {
        spawned |= opens(&ex.wake(&mut ctx), &p);
        ex.place != here && spawned
    });
    assert_eq!(ex.place, Place::Folder(sub));
}

#[test]
fn opening_a_disk_image_asks_before_mounting_it() {
    use reprisekit::controls::form::Event;
    let dir = tempfile::tempdir().expect("a temp dir");
    dir.file("stick.img", b"image");
    let (mut ctx, mut ex) = folder_window(dir.path());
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
    let bus = reprisebus::testbus::bus();
    // No UDisks2 on this bus, so the mount fails.
    let client = zbus::block_on(async { reprisebus::testbus::connect(&bus.1).await });
    let dir = tempfile::tempdir().expect("a temp dir");
    let image = dir.file("stick.img", b"image");
    let (mut ctx, mut ex) = window_at(glass(false), Place::Folder(dir.path().to_path_buf()));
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

#[test]
fn a_picture_opens_in_the_image_viewer_with_the_windows_sort() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let photo = dir.file("a.png", b"\x89PNG\r\n\x1a\n");
    let (mut ctx, mut ex) = folder_window(dir.path());
    let modified =
        (ex.sv.fields.iter()).position(|f| *f == Field::Modified).expect("a Date Modified column");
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
    dir.file("c.txt", "");
    ex.search_run = |q, _| {
        let found = ["a.png", "week 1/b.png", "c.txt"];
        Some(found.map(|n| q.root.join(n)).to_vec().into())
    };
    ex.search_focus();
    let typed = |sym: u32, text: Option<&str>| {
        Event::Key(repriseapp::KeyInput::pressed(sym, text, repriseapp::Mods::default()))
    };
    ex.event(MAIN, typed(u32::from('p'), Some("p")), &mut ctx);
    ex.event(MAIN, typed(keysym::RETURN, None), &mut ctx);
    wake_until(&mut ex, &mut ctx, |ex| ex.search.shown().is_some());
    let at = (ex.items.iter().position(|it| it.path == deep)).expect("found");
    ex.sv.selection.set_only(Some(at));
    let spawn = ex.open_selected_as(ScriptOpen::Terminal, &mut ctx).spawn;
    let (named, found) = spawn[0].split_at(spawn[0].len() - 3);
    assert!(named.ends_with(&[deep.clone().into_os_string()]), "{spawn:?}");
    let mut pictures: Vec<_> = found[1..].to_vec();
    pictures.sort();
    assert_eq!(found[0], "--found");
    assert_eq!(pictures, [photo.clone().into_os_string(), deep.into()]);
    assert!(ex.slide_show().spawn[0].iter().any(|a| a == "--found"));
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
    let dir = tempfile::tempdir().expect("a temp dir");
    let (part, ran) = (dir.path().join("part"), dir.path().join("ran"));
    let body = format!(
        "printf '%s %s' \"$XDG_ACTIVATION_TOKEN\" \"$1\" >'{}' && mv '{}' '{}'",
        part.display(),
        part.display(),
        ran.display()
    );
    let editor = reprisebus::testbus::script(dir.path(), "editor", &body);
    let file = dir.file("a b.txt", "");
    let entry = |dbus: &str| {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=Editor\nExec={} %U\n{dbus}\n",
            editor.display()
        );
        reprisefs::apps::parse_desktop(&text, &"org.example.Editor.desktop".parse().unwrap())
            .expect("an entry")
    };
    let (mut ctx, mut ex) = folder_window(dir.path());
    let open = |ex: &mut Explorer, e: &reprisefs::apps::AppEntry| {
        ex.app_index = vec![e.clone()].into();
        let argv = reprisefs::apps::open_argv(e, "foot", &file).expect("an argv");
        ex.start_app(vec![argv], Some(e.id.app_id()), None, &e.name)
    };

    let reply = open(&mut ex, &entry("DBusActivatable=true"));
    assert!(reply.spawn.is_empty(), "started by Explorer");
    assert_eq!(reply.handoffs, 1, "a token is asked for");
    hand(&mut ex, Some("tok"), &mut ctx);
    until("the editor ran", || ran.exists());
    let uri = format!("file://{}", reprisefs::trash::percent_encode(&file));
    assert_eq!(std::fs::read_to_string(&ran).unwrap(), format!("tok {uri}"));

    let reply = open(&mut ex, &entry(""));
    assert_eq!(reply.spawn.len(), 1, "the host starts it");
    assert_eq!(reply.handoffs, 0);
}
