use super::*;

/// New Folder creates the default name, selects it and opens the rename box on it.
#[test]
fn new_folder_creates_the_folder_and_starts_a_rename() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    ex.run(Command::NewFolder, &mut ctx);

    assert!(dir.path().join("New Folder").is_dir());
    let i = ex
        .items
        .iter()
        .position(|it| it.name == "New Folder")
        .expect("the new folder is listed");
    assert_eq!(ex.sv.edit.as_ref().map(|(j, _)| *j), Some(i));
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::New));
}

#[test]
fn new_from_a_template_copies_it_under_its_name_and_starts_a_rename() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let templates = tempfile::tempdir().expect("a temp dir");
    let template = templates.path().join("Report.odt");
    std::fs::write(&template, "body").expect("write");
    std::fs::write(dir.path().join("Report.odt"), "mine").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    ex.run(Command::NewFrom(template), &mut ctx);

    let made = dir.path().join("Report (2).odt");
    assert_eq!(std::fs::read_to_string(&made).expect("read"), "body");
    let i = ex.index_of(&made).expect("the copy is listed");
    assert_eq!(ex.sv.edit.as_ref().map(|(j, _)| *j), Some(i));
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::New));
}

/// A New Text Document whose name appeared after the last listing leaves that file as it was and reports the clash.
#[test]
fn new_text_document_never_truncates_an_unlisted_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    let taken = dir.path().join("New Text Document.txt");
    std::fs::write(&taken, "keep me").expect("write");

    ex.new_item(crate::fileops::New::TextDocument, &mut ctx);

    assert_eq!(std::fs::read_to_string(&taken).expect("read"), "keep me");
    assert!(
        matches!(ex.dialog(), Some(Dialog::Message { .. })),
        "the clash is reported"
    );
    assert_eq!(ex.undo, None);
}

#[test]
fn create_shortcut_writes_a_launcher_beside_the_file() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.sv.selection.set_only(Some(0));

    ex.run(Command::CreateShortcut, &mut ctx);
    ex.finish_puts(&mut ctx);

    let text = std::fs::read_to_string(dir.path().join("Shortcut to a.txt.desktop"))
        .expect("the shortcut");
    assert!(text.starts_with("[Desktop Entry]\nType=Application\n"));
    assert!(text.contains("Name=Shortcut to a.txt\n"));
    let target = dir.path().join("a.txt");
    let exec = reprisefs::apps::exec_arg(&target.to_string_lossy());
    assert!(text.contains(&format!("Exec=xdg-open {exec}\n")), "{text}");
}

#[test]
fn a_scripts_shortcut_wears_the_icon_of_a_program() {
    use reprisekit::icontheme::{IconCache, IconTheme};
    let themes = tempfile::tempdir().expect("a temp dir");
    let icons = themes.path().join("test/scalable/mimetypes");
    std::fs::create_dir_all(&icons).expect("mkdir");
    let index = "[Icon Theme]\nName=Test\nDirectories=scalable/mimetypes\n\n\
                 [scalable/mimetypes]\nSize=48\nType=Scalable\nMinSize=8\nMaxSize=512\n";
    std::fs::write(themes.path().join("test/index.theme"), index).expect("write");
    std::fs::write(icons.join("application-x-executable.svg"), "<svg/>").expect("write");
    let dir = tempfile::tempdir().expect("a temp dir");
    let script = dir.path().join("lamp.py");
    std::fs::write(&script, "#!/usr/bin/python3\n").expect("write");
    let mut ctx = test_ctx();
    ctx.icons = IconCache::new(IconTheme::load("test", &[themes.path().to_path_buf()]));
    let mut icon_with = |mode| {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(mode)).expect("chmod");
        let place = Place::Folder(dir.path().to_path_buf());
        let mut ex = crate::tests::test_explorer(place, &mut ctx);
        ex.sv.selection.set_only(ex.index_of(&script));
        ex.run(Command::CreateShortcut, &mut ctx);
        ex.finish_puts(&mut ctx);
        let made = dir.path().join("Shortcut to lamp.py.desktop");
        let l = reprisefs::launcher::Launcher::read(&made).expect("the shortcut");
        std::fs::remove_file(made).expect("remove");
        l.icon
    };
    let runs = Some("application-x-executable".to_string());
    assert_eq!(icon_with(0o755), runs);
    assert_ne!(icon_with(0o644), runs, "a text file");
}

/// A rename joins the undo stack: Edit's first row offers it and Undo restores the old name.
#[test]
fn undo_reverses_a_rename() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    ex.sv.edit = Some((0, reprisekit::textedit::TextEdit::new("b.txt", false)));
    ex.commit_rename(&mut ctx);
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::Rename));

    ex.run(Command::Undo, &mut ctx);
    ex.finish_puts(&mut ctx);

    assert!(dir.path().join("a.txt").is_file());
    assert!(!dir.path().join("b.txt").exists());
    let a = ex.index_of(&dir.path().join("a.txt"));
    assert_eq!(ex.sv.selection.focus, a, "a.txt has the focus");
    assert_eq!(
        ex.sv.selection.set,
        a.into_iter().collect(),
        "a.txt is the selection"
    );
}

/// The folder watch fires as New > Folder writes its folder; that re-listing must not take the rename box away.
#[test]
fn a_refresh_keeps_an_open_rename_box() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::NewFolder, &mut ctx);
    assert!(ex.sv.edit.is_some(), "the rename box opened");

    std::fs::write(dir.path().join("a.txt"), "1").expect("write");
    ex.refresh(&mut ctx);

    let (i, _) = ex.sv.edit.as_ref().expect("the rename box is still up");
    assert_eq!(ex.items[*i].name, "New Folder");
}

/// A picture alone on the clipboard pastes as a new file in `[screenshot] format` (PNG by
/// default), selected with its rename begun and undone as a New.
#[test]
fn a_pasted_picture_saves_as_a_new_file_and_starts_a_rename() {
    use reprisefs::stillfile::{Pixels, PngLevel, Still};
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    repriseapp::fake_clipboard_files(false);
    repriseapp::fake_clipboard_image(true);

    let reply = ex.begin_paste(false);
    assert!(
        reply.paste_image && !reply.paste_files,
        "the picture is read"
    );
    let png =
        reprisefs::stillfile::encode(Pixels::Rgb(&[255, 0, 0]), 1, 1, &Still::Png(PngLevel::Fast))
            .expect("a PNG");
    ex.pasted_image(png, &mut ctx);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !ex.reads.is_empty() && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(5));
        ex.take_reads(&mut ctx);
    }

    let names: Vec<String> = std::fs::read_dir(dir.path())
        .expect("list")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    let [name] = &names[..] else {
        panic!("one file: {names:?}")
    };
    assert!(
        name.starts_with("Pasted image ") && name.ends_with(".png"),
        "{name}"
    );
    let i = ex.index_of(&dir.path().join(name)).expect("listed");
    assert_eq!(ex.sv.edit.as_ref().map(|(j, _)| *j), Some(i));
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::New));
    repriseapp::fake_clipboard_image(false);
}

/// New > Shortcut to a folder: Next reads the location and offers its name, Finish writes a
/// trusted launcher opening it in Explorer, selected out of rename and undone as a New.
#[test]
fn new_shortcut_writes_a_launcher_for_the_location_selected_out_of_rename() {
    use reprisekit::controls::{form, wizard};
    let dir = tempfile::tempdir().expect("a temp dir");
    let music = dir.path().join("Music");
    std::fs::create_dir(&music).expect("mkdir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);

    ex.run(Command::NewShortcut, &mut ctx);
    let Some(Dialog::NewShortcut(w)) = ex.dialogs.up_mut() else {
        panic!("the wizard is up")
    };
    w.wizard.set_location(&music.to_string_lossy());
    let next = form::Event::Pressed(wizard::NEXT);
    ex.new_shortcut_answered(next, &mut ctx);
    let Some(Dialog::NewShortcut(w)) = ex.dialogs.up() else {
        panic!("the wizard stays up")
    };
    assert_eq!(w.wizard.name(), "Music", "the folder's name is offered");
    ex.new_shortcut_answered(next, &mut ctx);

    let made = dir.path().join("Music.desktop");
    let text = std::fs::read_to_string(&made).expect("the launcher");
    let exec = reprisefs::apps::exec_arg(&music.to_string_lossy());
    assert!(
        text.contains(&format!("Exec=reprise-explorer {exec}\n")),
        "{text}"
    );
    assert!(reprisefs::apps::read_trusted(&made).is_some());
    assert!(ex.dialog().is_none(), "Finish closes the wizard");
    assert_eq!(ex.selected_paths(), std::slice::from_ref(&made));
    assert!(
        ex.sv.edit.is_none(),
        "the wizard named it, so no rename begins"
    );
    ex.finish_puts(&mut ctx);
    assert_eq!(ex.undo, Some(reprisefs::undo::Label::New));
}

#[test]
fn new_shortcut_to_a_command_that_is_not_there_says_so_and_stays_on_its_page() {
    use reprisekit::controls::newshortcut::Page;
    use reprisekit::controls::{form, wizard};
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::NewShortcut, &mut ctx);
    let Some(Dialog::NewShortcut(w)) = ex.dialogs.up_mut() else {
        panic!("the wizard is up")
    };
    w.wizard.set_location("reprise-no-such-program --flag");
    ex.new_shortcut_answered(form::Event::Pressed(wizard::NEXT), &mut ctx);
    let Some(Dialog::NewShortcut(w)) = ex.dialogs.up() else {
        panic!("the wizard stays up")
    };
    assert_eq!(w.wizard.page, Page::Target);
    assert!(
        !dir.path().read_dir().expect("list").any(|_| true),
        "nothing written"
    );
}

#[test]
fn a_file_dropped_on_new_shortcuts_location_takes_the_place_of_its_text() {
    use repriseapp::Extended;
    use reprisekit::controls::newshortcut::{Page, Picked};
    use reprisekit::controls::{form, wizard};
    use reprisekit::textedit::paths_line;
    let dir = tempfile::tempdir().expect("a temp dir");
    let script = dir.path().join("moon lamp.txt");
    std::fs::write(&script, "x").expect("write");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::NewShortcut, &mut ctx);
    let win = ex.dialog_win();
    let mut app = crate::Lazy {
        start: crate::parse_args([dir.path().as_os_str().to_os_string()]),
        inner: Some(ex),
        units: reprisekit::theme::TextUnits::ONE,
    };
    let px = ctx.theme.fonts.size_px;
    let mut drop = |file: &std::path::Path| {
        let drops = app.drop_form(win).expect("the wizard takes drops");
        let at = drops.form.rect("location").expect("the location field");
        assert!(drops.form.drag_over(at.x + 6, at.y + 6, &ctx.text, px));
        let landed = drops.form.land_drop(&ctx.text, px).expect("on the field");
        let out = drops.form.drop_file(landed, file).expect("it names a file");
        let ex = app.inner.as_mut().expect("the window");
        ex.new_shortcut_answered(out, &mut ctx);
        let Some(Dialog::NewShortcut(w)) = ex.dialogs.up() else {
            panic!("the wizard is up")
        };
        let typed = match w.wizard.picked() {
            Some(Picked::Typed(text)) => text.to_string(),
            other => panic!("{other:?}"),
        };
        ex.new_shortcut_answered(form::Event::Pressed(wizard::NEXT), &mut ctx);
        let Some(Dialog::NewShortcut(w)) = ex.dialogs.up_mut() else {
            panic!("the wizard stays up")
        };
        let page = w.wizard.page;
        if page == Page::Name {
            w.wizard.refuse("", &ex.forms);
        }
        (typed, page)
    };
    // One word: another program's list can name a path that reads as a command line.
    let line = std::path::Path::new("/bin/sh -c x");
    assert_eq!(drop(line), ("'/bin/sh -c x'".to_string(), Page::Target));
    assert_eq!(drop(&script), (paths_line(&[&script]), Page::Name));
    let cut = std::path::Path::new("/bin/sh\nx");
    assert_eq!(drop(cut).0, paths_line(&[&script]), "no part of a path");
}

#[test]
fn new_shortcut_cut_short_keeps_its_buttons_in_it_and_tabs_through_its_scrolled_body() {
    use reprisekit::controls::wizard;
    let dir = tempfile::tempdir().expect("a temp dir");
    let mut ctx = test_ctx();
    let mut ex = crate::tests::test_explorer(Place::Folder(dir.path().to_path_buf()), &mut ctx);
    ex.run(Command::NewShortcut, &mut ctx);
    ctx.text_size = 150;
    let u = ctx.forms().text;
    let cw = u.len(wizard::CLIENT.0);
    ctx.size = (cw, 464);
    let win = ex.dialog_win();
    ex.event(win, repriseapp::Event::Blink, &mut ctx);
    fn page(ex: &Explorer) -> &reprisekit::controls::wizard::Wizard {
        match ex.dialogs.up() {
            Some(Dialog::NewShortcut(w)) => &w.wizard.wizard,
            _ => panic!("the wizard is up"),
        }
    }
    assert!(page(&ex).fit.scrolls(&page(&ex).form));
    for id in [wizard::BACK, wizard::NEXT, wizard::CANCEL] {
        let r = u.rect(page(&ex).form.item(id).unwrap().rect);
        assert!(r.bottom() <= 464, "{id} {r:?} inside the client");
    }
    let tab = repriseapp::Event::Key(repriseapp::KeyInput {
        sym: reprisekit::textedit::keysym::TAB,
        utf8: None,
        mods: repriseapp::Mods::default(),
        edit: None,
    });
    let mut scrolled = false;
    for _ in 0..6 {
        ex.event(win, tab.clone(), &mut ctx);
        let p = page(&ex);
        scrolled |= p.fit.offset().1 > 0;
        let i = p.form.focus().unwrap();
        if ![wizard::BACK, wizard::NEXT, wizard::CANCEL].contains(&p.form.items[i].id) {
            let r = p.form.focus_part_px().unwrap();
            let clip = p.fit.clip(&p.form);
            assert_eq!(
                clip.intersect(&r),
                r,
                "{} shows in the view",
                p.form.items[i].id
            );
        }
    }
    assert!(
        scrolled,
        "the programs list below the fold scrolled the body"
    );
    let mut c = reprisekit::raster::Canvas::new(cw as u32, 464);
    ex.draw_dialog(&mut c, &ctx);
    let Some(page) = ex.shortcut_page(&ctx) else {
        panic!("the wizard is up")
    };
    let again = repriseapp::formscroll::follow(&mut page.fit, &mut page.form, &ctx);
    assert!(!again, "a draw leaves the fit as it was");
}
