use super::*;
use reprisebus::testsession::TestDir as _;
use reprisekit::controls::form::Screen;

fn pick_row(a: &mut SettingsApp, i: usize) {
    let page = &mut a.sheet.pages[Page::Background.index()];
    if let Some(list) = page.list_mut(backgroundpage::WALLPAPER) {
        list.select(i, 11);
    }
    a.pick_wallpaper();
}

/// The picture shown once the folder is listed and its file decoded.
fn settle(a: &mut SettingsApp) -> Option<String> {
    until("the picture never landed", || {
        a.wake();
        a.listing.is_none() && a.decoding.is_none()
    });
    a.picture.as_ref().map(|p| p.path.clone())
}

/// As once the page has opened.
fn opened(path: PathBuf) -> SettingsApp {
    let mut a = SettingsApp::open(path, "us".into());
    a.wallpaper_icons = Some(Default::default());
    a
}

#[test]
fn the_background_list_picks_and_writes_a_builtin() {
    // Under Blue "(None)" is an empty image, which stands for none rather than Blue's default.
    let dir = scratch("builtin");
    let path = dir.file("config.toml", "[appearance]\ninterface = \"blue\"\n");
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let at = backgroundpage::selected(&a.sheet.pages[Page::Background.index()]);
    assert_eq!(
        at.and_then(|i| a.list_rows.row(i)),
        Some(backgroundpage::Row::Builtin(backgroundpage::builtin("reprise:tarn/blue").unwrap()))
    );
    let dusk =
        backgroundpage::builtins().iter().position(|b| b.to_string() == "ridges/dusk").unwrap();
    assert!(
        a.wallpapers.is_empty() && a.slide_folders().is_empty(),
        "a built-in is neither a picture file nor a slideshow folder"
    );
    pick_row(&mut a, dusk + 2);
    assert_eq!(a.want.wallpaper, "reprise:ridges/dusk");
    assert!(a.apply());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("image = \"reprise:ridges/dusk\""), "{text}");
    pick_row(&mut a, 0);
    assert!(a.apply());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("image = \"\""), "{text}");
}

#[test]
fn the_background_list_marks_the_picture_of_the_look_picked_on_appearance() {
    let path = scratch("look-picked").file("config.toml", "[appearance]\ninterface = \"blue\"\n");
    let mut a = opened(path);
    for (look, picture) in [("glass", "reprise:flow/glass"), ("blue", "reprise:tarn/blue")] {
        let appearance = Page::Appearance.index();
        let row = crate::model::INTERFACES.iter().position(|(v, _)| *v == look).unwrap();
        a.sheet.pages[appearance].set_combo("interface", row);
        a.sheet_event(propsheet::Event::Page(appearance, form::Event::Changed("interface")));
        let at = backgroundpage::selected(&a.sheet.pages[Page::Background.index()]);
        let marked = at.and_then(|i| a.list_rows.row(i));
        let want = backgroundpage::Row::Builtin(backgroundpage::builtin(picture).unwrap());
        assert_eq!(marked, Some(want), "{look}");
    }
}

#[test]
fn a_picture_picked_for_one_desktop_is_written_to_its_entry() {
    let dir = scratch("per-desktop");
    let path = dir.file(
        "config.toml",
        "[workspaces]\ncount = 3\n[wallpaper]\nimage = \"reprise:tarn/blue\"\n",
    );
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let bg = Page::Background.index();
    let use_for = |a: &mut SettingsApp, i: usize| {
        a.sheet.pages[bg].set_combo(backgroundpage::USE_FOR, i);
        a.sheet_event(propsheet::Event::Page(bg, form::Event::Changed(backgroundpage::USE_FOR)));
    };
    let row_of = |uri: &str| {
        let b = backgroundpage::builtin(uri).unwrap();
        backgroundpage::builtins().iter().position(|x| *x == b).unwrap() + 2
    };
    use_for(&mut a, 2);
    assert_eq!(
        backgroundpage::selected(&a.sheet.pages[bg]),
        Some(0),
        "a desktop without its own is as everywhere else"
    );
    assert!(
        matches!(
            a.sheet.pages[bg].control(backgroundpage::MODE),
            Some(form::Control::Combo(c)) if !c.enabled
        ),
        "no slideshow per desktop"
    );
    pick_row(&mut a, row_of("reprise:ridges/dusk") + 1);
    assert_eq!(a.want.wallpaper, "reprise:tarn/blue");
    assert_eq!(a.want.wallpaper_desktops, ["", "reprise:ridges/dusk"]);
    assert!(a.apply());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains(r#"desktops = ["", "reprise:ridges/dusk"]"#), "{text}");
    use_for(&mut a, 0);
    assert_eq!(backgroundpage::selected(&a.sheet.pages[bg]), Some(row_of("reprise:tarn/blue")));
    use_for(&mut a, 2);
    pick_row(&mut a, 1);
    assert_eq!(a.want.wallpaper_desktops, ["", "none"]);
    pick_row(&mut a, row_of("reprise:tarn/blue") + 1);
    assert!(a.want.wallpaper_desktops.is_empty());
}

#[test]
fn browse_opens_on_the_own_wallpapers_folder_or_pictures_not_where_the_last_dialog_closed() {
    if !reprisebus::testsession::alone(|_| ()) {
        return;
    }
    repriseapp::filedlg::remember_as("reprise-settings");
    let dir = scratch("browse-start");
    let export = dir.file("Other/settings.toml", "");
    let dunes = dir.file("Walls/dunes.jpg", b"x");
    let coast = dir.file("Walls/coast.jpg", b"x");
    let home = PathBuf::from(std::env::var_os("HOME").expect("a home"));
    let bay = home.file("Pictures/bay.jpg", b"x");
    let mut ctx = test_ctx();
    let mut pick = |a: &mut SettingsApp, name: &str| {
        a.add.as_mut().expect("the file dialog").type_file_name(name);
        let enter = Event::Key(KeyInput::for_tests(keysym::RETURN, Mods::default()));
        a.event(ADD_WIN, enter, &mut ctx);
        wake_until(a, "the dialog never closed", |a| a.add.is_none());
    };
    let bg = Page::Background.index();
    for (shown, name, picked) in
        [(dunes.as_path(), "coast.jpg", coast), (Path::new("reprise:tarn/blue"), "bay.jpg", bay)]
    {
        let config = dir.file("config.toml", format!("[wallpaper]\nimage = {shown:?}\n"));
        let mut a = opened(config);
        a.open_add(Pick::Autostart);
        pick(&mut a, &export.to_string_lossy());
        a.sheet_event(propsheet::Event::Page(bg, form::Event::Pressed(backgroundpage::BROWSE)));
        pick(&mut a, name);
        assert_eq!(a.want.wallpaper, picked.to_string_lossy());
    }
}

#[test]
fn a_slideshow_folder_survives_a_switch_to_picture_and_its_first_picture_reaches_the_monitor() {
    let dir = scratch("slide-folder");
    let (walls, trips) = (dir.join("Walls"), dir.join("Trips"));
    std::fs::create_dir_all(&walls).unwrap();
    std::fs::create_dir_all(&trips).unwrap();
    for f in ["anim.gif", "coast10.jpg", "Coast9.jpg"] {
        std::fs::write(trips.join(f), b"x").unwrap();
    }
    let path = dir.join("config.toml");
    let wall = walls.join("dunes.jpg");
    std::fs::write(&path, format!("[wallpaper]\nimage = {:?}\n", wall)).unwrap();
    let mut a = opened(path);
    let state = dir.join("settings.toml");
    a.state_path = Some(state.clone());
    let bg = Page::Background.index();
    let mode = |a: &mut SettingsApp, i: usize| {
        a.sheet.pages[bg].set_combo(backgroundpage::MODE, i);
        a.sheet_event(propsheet::Event::Page(bg, form::Event::Changed(backgroundpage::MODE)));
    };
    let name = |p: &Path| p.to_string_lossy().into_owned();

    mode(&mut a, 1);
    assert_eq!(a.want.slideshow, name(&walls), "the wallpaper's folder");
    a.slide_folder(trips.clone());
    assert_eq!(
        settle(&mut a),
        Some(name(&trips.join("Coast9.jpg"))),
        "the desktop's first slide: no .gif, Coast9 before coast10"
    );

    mode(&mut a, 0);
    assert_eq!(a.want.slideshow, "");
    writes_landed(&mut a);
    assert_eq!(winstate::read_all(&state).slideshow, name(&trips));
    mode(&mut a, 1);
    assert_eq!(a.want.slideshow, name(&trips), "the folder picked before");
}

#[test]
fn a_picture_added_to_the_slideshow_folder_becomes_the_monitors_first_slide() {
    let dir = scratch("slide-relist");
    let trips = dir.folder("Trips");
    trips.file("coast.jpg", b"x");
    let path = dir.file("config.toml", format!("[wallpaper]\nslideshow = {:?}\n", trips));
    let mut a = opened(path);
    a.waker = Some(repriseapp::waker());
    a.want_preview();
    assert_eq!(settle(&mut a), Some(trips.join("coast.jpg").to_string_lossy().into_owned()));

    let bay = trips.file("bay.jpg", b"x");
    wake_until(&mut a, "bay sorts first", |a| {
        a.picture.as_ref().is_some_and(|p| Path::new(&p.path) == bay)
    });
}

#[test]
fn the_monitor_follows_the_running_slideshows_picture() {
    // A folder picked shows its first picture until the compositor picks from it.
    let dir = scratch("slide-live");
    let (trips, walks) = (dir.join("Trips"), dir.join("Walks"));
    for (folder, files) in [(&trips, ["coast.jpg", "lake.jpg"]), (&walks, ["fell.jpg", "moor.jpg"])]
    {
        std::fs::create_dir_all(folder).unwrap();
        for f in files {
            std::fs::write(folder.join(f), b"x").unwrap();
        }
    }
    let path = dir.file("config.toml", format!("[wallpaper]\nslideshow = {trips:?}\n"));
    let mut a = opened(path);
    let state = dir.join("state.toml");
    a.compositor_state = Some(state.clone());
    let slide = |a: &mut SettingsApp, p: &Path| {
        std::fs::write(&state, format!("slideshow_picture = {p:?}\n")).unwrap();
        a.slide_moved.store(true, Ordering::Release);
    };
    let name = |p: &Path| Some(p.to_string_lossy().into_owned());
    a.want_preview();
    assert_eq!(settle(&mut a), name(&trips.join("coast.jpg")));
    slide(&mut a, &trips.join("lake.jpg"));
    assert_eq!(settle(&mut a), name(&trips.join("lake.jpg")), "the next picture");

    a.slide_folder(walks.clone());
    assert_eq!(settle(&mut a), name(&walks.join("fell.jpg")), "a folder not yet applied");
    assert!(a.apply());
    assert_eq!(settle(&mut a), name(&walks.join("fell.jpg")));
    slide(&mut a, &walks.join("moor.jpg"));
    assert_eq!(settle(&mut a), name(&walks.join("moor.jpg")));
}

#[test]
fn a_picture_picked_for_one_monitor_is_written_to_its_outputs_entry() {
    let dir = scratch("per-monitor");
    let path = dir.file("config.toml", "[wallpaper]\nimage = \"reprise:tarn/blue\"\n\n[[outputs]]\nname = \"HDMI-A-1\"\nscale = 2\n");
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let mut ctx = test_ctx();
    let heads = vec![displaypage::test_head("DP-1"), displaypage::test_head("HDMI-A-1")];
    a.event(MAIN, Event::Heads(heads), &mut ctx);
    let bg = Page::Background.index();
    let c = a.sheet.pages[bg].combo(backgroundpage::USE_FOR).unwrap();
    let (rows, keeps): (Vec<_>, Vec<_>) = c.items.iter().map(|i| (i.text.clone(), i.keep)).unzip();
    assert_eq!(rows[rows.len() - 2..], ["1. DELL U2412M (DP-1)", "2. DELL U2412M (HDMI-A-1)"]);
    assert_eq!(
        keeps[keeps.len() - 2..],
        [" (DP-1)".len(), " (HDMI-A-1)".len()],
        "a cut row keeps the connector part"
    );
    let use_for = |a: &mut SettingsApp, i: usize| {
        a.sheet.pages[bg].set_combo(backgroundpage::USE_FOR, i);
        a.sheet_event(propsheet::Event::Page(bg, form::Event::Changed(backgroundpage::USE_FOR)));
    };
    let row_of = |uri: &str| {
        let b = backgroundpage::builtin(uri).unwrap();
        backgroundpage::builtins().iter().position(|x| *x == b).unwrap() + 2
    };
    use_for(&mut a, rows.len() - 1);
    pick_row(&mut a, row_of("reprise:fold/sand") + 1);
    a.sheet.pages[bg].set_combo(backgroundpage::POSITION, 4);
    a.sheet_event(propsheet::Event::Page(bg, form::Event::Changed(backgroundpage::POSITION)));
    assert_eq!(a.want.wallpaper, "reprise:tarn/blue");
    assert_eq!(a.want.wallpaper_position, "fill");
    assert_eq!(a.bg().wallpaper, "reprise:fold/sand");
    assert!(a.apply());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(
        text.ends_with(
            "name = \"HDMI-A-1\"\nscale = 2\nmonitor = \"Dell Inc.|DELL U2412M|\"\n\
             wallpaper = \"reprise:fold/sand\"\nwallpaper_position = \"center\"\n"
        ),
        "{text}"
    );
    let c = repriseconf::config::Config::parse(&text).unwrap();
    let own: Vec<_> = c.wallpaper.own_pictures().map(|o| (&*o.name, o.image.as_deref())).collect();
    assert_eq!(own, [("HDMI-A-1", Some(Path::new("reprise:fold/sand")))]);
    pick_row(&mut a, 1);
    assert!(a.apply());
    let c = repriseconf::config::Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let hdmi = (c.wallpaper.outputs.iter()).find(|o| o.name == "HDMI-A-1");
    assert!(hdmi.unwrap().plain, "(None) is no picture on this monitor");
    use_for(&mut a, 0);
    pick_row(&mut a, row_of("reprise:ridges/dusk"));
    assert!(a.apply());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("fold/sand"), "all monitors take the pick: {text}");
    assert!(text.contains("wallpaper_position = \"center\""), "{text}");
    assert!(text.contains("image = \"reprise:ridges/dusk\""), "{text}");
}

#[test]
fn the_shared_picture_picked_for_one_monitor_stays_when_the_shared_one_changes() {
    let dir = scratch("per-monitor-shared");
    let picture = dir.join("cat.png");
    for shared in ["reprise:tarn/blue", picture.to_str().unwrap()] {
        let path = dir.file("config.toml", format!("[wallpaper]\nimage = {shared:?}\n"));
        let mut a = SettingsApp::open(path.clone(), "us".into());
        a.wallpapers = vec![picture.clone()];
        let connected = |a: &mut SettingsApp, names: &[&str]| {
            let heads = names.iter().copied().map(displaypage::test_head).collect();
            a.event(MAIN, Event::Heads(heads), &mut test_ctx());
        };
        connected(&mut a, &["DP-1", "DP-2", "HDMI-A-1"]);
        let bg = Page::Background.index();
        let use_for = |a: &mut SettingsApp, i: usize| {
            a.sheet.pages[bg].set_combo(backgroundpage::USE_FOR, i);
            a.sheet_event(propsheet::Event::Page(
                bg,
                form::Event::Changed(backgroundpage::USE_FOR),
            ));
        };
        let rows = backgroundpage::use_for_rows(&a.want, &a.bg_monitors()).len();
        use_for(&mut a, rows - 1);
        connected(&mut a, &["DP-1", "HDMI-A-1"]);
        let row = (0..)
            .find(|&i| match a.list_rows.row(i).unwrap() {
                backgroundpage::Row::Builtin(b) => b.uri() == shared,
                backgroundpage::Row::Picture(_) => true,
                _ => false,
            })
            .unwrap();
        pick_row(&mut a, row);
        a.fill_wallpapers();
        assert_eq!(
            backgroundpage::selected(&a.sheet.pages[bg]),
            Some(row),
            "{shared}: the row stays picked"
        );
        assert!(a.apply());
        let text = std::fs::read_to_string(&path).unwrap();
        let c = repriseconf::config::Config::parse(&text).unwrap();
        let own: Vec<_> =
            c.wallpaper.own_pictures().map(|o| (&*o.name, o.image.as_deref())).collect();
        assert_eq!(own, [("HDMI-A-1", Some(Path::new(shared)))], "{text}");
    }
}

#[test]
fn a_picture_or_folder_whose_name_is_not_utf8_is_refused_when_picked() {
    let dir = scratch("not-utf8");
    let mut a = opened(dir.join("config.toml"));
    let before = a.want.clone();
    let picked = dir.join(std::ffi::OsStr::from_bytes(b"caf\xe9.png"));
    for pick in [SettingsApp::browsed, SettingsApp::slide_folder] {
        pick(&mut a, picked.clone());
        assert!(a.error.is_shown());
        assert!(a.want == before);
        a.error.close();
    }
}

#[test]
fn a_desktop_without_its_own_picture_shows_the_slideshow() {
    let dir = scratch("desktop-slides");
    let (walls, trips) = (dir.join("Walls"), dir.join("Trips"));
    std::fs::create_dir_all(&walls).unwrap();
    std::fs::create_dir_all(&trips).unwrap();
    walls.file("dunes.jpg", b"x");
    trips.file("coast.jpg", b"x");
    let path = dir.join("config.toml");
    let wall = walls.join("dunes.jpg");
    std::fs::write(
        &path,
        format!("[workspaces]\ncount = 2\n[wallpaper]\nimage = {wall:?}\nslideshow = {trips:?}\n"),
    )
    .unwrap();
    let mut a = opened(path);
    a.wallpapers = vec![wall.clone()];
    let bg = Page::Background.index();
    let name = |p: &Path| Some(p.to_string_lossy().into_owned());
    a.want_preview();
    assert_eq!(settle(&mut a), name(&trips.join("coast.jpg")));

    a.sheet.pages[bg].set_combo(backgroundpage::USE_FOR, 2);
    a.sheet_event(propsheet::Event::Page(bg, form::Event::Changed(backgroundpage::USE_FOR)));
    assert_eq!(settle(&mut a), name(&trips.join("coast.jpg")));
    let rows = backgroundpage::builtins().len() + 5;
    assert_eq!(backgroundpage::selected(&a.sheet.pages[bg]), Some(0));
    pick_row(&mut a, rows - 1);
    assert_eq!(a.want.wallpaper_desktops, ["", &*name(&wall).unwrap()]);
    a.want_preview();
    assert_eq!(settle(&mut a), name(&wall));
}

#[test]
fn a_slideshow_folder_picked_for_all_monitors_takes_their_own_pictures_away() {
    let dir = scratch("per-monitor-slides");
    let slides = dir.folder("Slides");
    let path = dir.join("config.toml");
    let own = |name: &str| {
        format!("[[outputs]]\nname = \"{name}\"\nwallpaper = \"reprise:fold/sand\"\n\n")
    };
    std::fs::write(&path, own("DP-1") + &own("HDMI-A-1") + &own("DP-9")).unwrap();
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let mut ctx = test_ctx();
    let heads = vec![displaypage::test_head("DP-1"), displaypage::test_head("HDMI-A-1")];
    a.event(MAIN, Event::Heads(heads), &mut ctx);
    a.slide_folder(slides);
    let kept: Vec<&str> = (a.want.output_wallpapers.iter()).map(|o| o.name.as_str()).collect();
    assert_eq!(kept, ["DP-9"]);
}

#[test]
fn restore_defaults_takes_the_connected_monitors_own_pictures_away() {
    let dir = scratch("restore-monitors");
    let path = dir.file(
        "config.toml",
        "[[outputs]]\nname = \"DP-1\"\nscale = 2\nwallpaper = \"reprise:fold/sand\"\n\
         wallpaper_position = \"center\"\n\n\
         [[outputs]]\nname = \"HDMI-A-1\"\nwallpaper = \"reprise:fold/sand\"\n\n\
         [[outputs]]\nname = \"DP-9\"\nwallpaper = \"reprise:fold/sand\"\n",
    );
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let mut ctx = test_ctx();
    let heads = vec![displaypage::test_head("DP-1"), displaypage::test_head("HDMI-A-1")];
    a.event(MAIN, Event::Heads(heads), &mut ctx);
    let bg = Page::Background;
    let lit = |a: &SettingsApp| match a.sheet.pages[bg.index()].item(propsheet::RESTORE) {
        Some(it) => matches!(it.control, form::Control::Button { enabled: true, .. }),
        None => panic!("Background has Restore Defaults"),
    };
    assert!(lit(&a), "the monitors' own keys are off their defaults");
    assert_eq!(
        apply::restore_question(bg, &a.restorable(bg)),
        "Restore the defaults on the Background page?\n\
         These settings go back to their defaults:\n    Pictures (DP-1)\n    \
         Position (DP-1)\n    Pictures (HDMI-A-1)"
    );
    a.restore_defaults(bg);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "[[outputs]]\nname = \"DP-1\"\nscale = 2\n\n\
         [[outputs]]\nname = \"DP-9\"\nwallpaper = \"reprise:fold/sand\"\n"
    );
    let kept: Vec<&str> = (a.want.output_wallpapers.iter()).map(|o| o.name.as_str()).collect();
    assert_eq!(kept, ["DP-9"]);
    assert_eq!(a.loaded, a.want);
    assert!(!lit(&a), "greyed once the connected monitors have none");
}

#[test]
fn restore_defaults_takes_out_the_pages_keys_the_file_sets_at_their_defaults() {
    let dir = scratch("restore-position");
    let path = dir.file(
        "config.toml",
        "[appearance]\ninterface = \"glass\"\n\n[wallpaper]\nposition = \"fill\"\n",
    );
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let bg = Page::Background;
    let lit = |a: &SettingsApp| match a.sheet.pages[bg.index()].item(propsheet::RESTORE) {
        Some(it) => matches!(it.control, form::Control::Button { enabled: true, .. }),
        None => panic!("Background has Restore Defaults"),
    };
    assert_eq!(a.loaded.wallpaper_position, "fill", "the default");
    assert!(lit(&a), "the file sets a Background key");
    assert_eq!(
        apply::restore_question(bg, &a.restorable(bg)),
        "Restore the defaults on the Background page?\n\
         These settings go back to their defaults:\n    Position"
    );
    a.restore_defaults(bg);
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(text, "[appearance]\ninterface = \"glass\"\n");
    assert_eq!(model::load(&text), a.loaded, "the file reads back as the sheet holds it");
    assert_eq!(a.loaded, a.want);
    assert!(!lit(&a), "greyed once the file sets none of the page's keys");
}

#[test]
fn restore_defaults_follows_a_key_another_program_sets_at_its_default() {
    // A key at its default reads the same as one left out, but Restore Defaults follows it.
    let dir = scratch("restore-external");
    let path = dir.join("config.toml");
    let glass = "[appearance]\ninterface = \"glass\"\n";
    std::fs::write(&path, glass).unwrap();
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let bg = Page::Background;
    let lit = |a: &SettingsApp| match a.sheet.pages[bg.index()].item(propsheet::RESTORE) {
        Some(it) => matches!(it.control, form::Control::Button { enabled: true, .. }),
        None => panic!("Background has Restore Defaults"),
    };
    assert!(!lit(&a), "the file sets no Background key");
    std::fs::write(&path, format!("{glass}\n[wallpaper]\nposition = \"fill\"\n")).unwrap();
    assert!(a.config_changed(), "the file sets one more key");
    assert!(lit(&a), "lit once the file sets wallpaper.position");
    std::fs::write(&path, glass).unwrap();
    assert!(a.config_changed(), "the file sets one key fewer");
    assert!(!lit(&a), "greyed once the file drops it");
}

#[test]
fn the_extensions_combo_follows_folder_options() {
    let path = scratch("extensions-external").file("config.toml", "");
    let mut a = SettingsApp::open(path.clone(), "us".into());
    let shown = |a: &SettingsApp| {
        a.sheet.pages[Page::Background.index()].combo_selected(backgroundpage::EXTENSIONS)
    };
    assert_eq!(shown(&a), Some(0), "Show");
    std::fs::write(&path, "[folders]\nhide_extensions = true\n").unwrap();
    assert!(a.config_changed());
    assert_eq!(shown(&a), Some(1), "Hide");
}

#[test]
fn a_picture_files_position_reads_and_writes_as_the_desktop_places_it() {
    // Set as Desktop Background names a picture without a position, which shows as Fill.
    use reprisekit::wallpaper::Position;
    let dir = scratch("file-position");
    let path = dir.join("config.toml");
    let picture = dir.join("photo.jpg");
    let text = format!(
        "[appearance]\ninterface = \"blue\"\n\n[wallpaper]\nimage = \"{}\"\n",
        picture.display()
    );
    std::fs::write(&path, &text).unwrap();
    let placed = |t: &str| repriseconf::config::Config::parse(t).unwrap().wallpaper.position;
    assert_eq!(placed(&text), Position::Fill);
    let mut a = SettingsApp::open(path.clone(), "us".into());
    assert_eq!(a.loaded.wallpaper_position, "fill");
    let shown = |a: &SettingsApp| {
        a.sheet.pages[Page::Background.index()].combo_selected(backgroundpage::POSITION)
    };
    assert_eq!(shown(&a), Some(0), "Fill");
    a.want.wallpaper_position = "stretch".into();
    assert!(a.apply());
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(placed(&text), Position::Stretch);
    assert_eq!(model::load(&text).wallpaper_position, "stretch");
}

#[test]
fn a_slideshow_under_the_default_builtin_fills_as_the_page_says() {
    let dir = scratch("slideshow-position");
    let path = dir.join("config.toml");
    let text = format!(
        "[appearance]\ninterface = \"blue\"\n\n[wallpaper]\nslideshow = \"{}\"\n",
        dir.display()
    );
    std::fs::write(&path, &text).unwrap();
    let c = repriseconf::config::Config::parse(&text).unwrap();
    assert!(c.wallpaper.image.is_some(), "Blue's built-in stays the image");
    assert_eq!(c.wallpaper.position, reprisekit::wallpaper::Position::Fill);
    let a = SettingsApp::open(path, "us".into());
    assert_eq!(a.loaded.wallpaper_position, "fill");
}

#[test]
fn fill_picked_for_one_monitor_under_the_default_builtin_fills_it() {
    let dir = scratch("monitor-fill");
    let path = dir.join("config.toml");
    let picture = dir.join("hills.jpg");
    std::fs::write(
        &path,
        format!(
            "[appearance]\ninterface = \"blue\"\n\n[[outputs]]\nname = \"HDMI-A-1\"\nwallpaper = \"{}\"\nwallpaper_position = \"center\"\n",
            picture.display()
        ),
    )
    .unwrap();
    let mut a = SettingsApp::open(path.clone(), "us".into());
    backgroundpage::set_for_monitor(
        &mut a.want,
        &outputwrite::plug(&[], "HDMI-A-1"),
        backgroundpage::OwnKey::Position,
        "fill".into(),
    );
    assert!(a.apply());
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("wallpaper_position"), "{text}");
    let c = repriseconf::config::Config::parse(&text).unwrap();
    assert_eq!(c.wallpaper.outputs[0].image.as_deref(), Some(picture.as_path()));
    assert_eq!(
        c.wallpaper.position_for("HDMI-A-1", "HDMI-A-1"),
        reprisekit::wallpaper::Position::Fill
    );
}

#[test]
fn restore_defaults_names_each_setting_as_the_page_labels_it() {
    let r = apply::Restorable {
        keys: vec![repriseconf::key("", "desktop_icons"), repriseconf::key("", "system_icons")],
        ..Default::default()
    };
    assert_eq!(
        apply::restore_question(Page::Background, &r),
        "Restore the defaults on the Background page?\n\
         These settings go back to their defaults:\n    Show the desktop's files\n    \
         Documents\n    Computer\n    Home"
    );
}

#[test]
fn another_glass_colour_draws_the_monitor_and_the_row_icons_again() {
    let path = scratch("glass-colour").join("config.toml");
    let image = "reprise:flow/glass";
    let text = format!("[appearance]\ninterface = \"glass\"\n[wallpaper]\nimage = \"{image}\"\n");
    std::fs::write(&path, text).unwrap();
    let mut a = SettingsApp::open(path, "us".into());
    let mut ctx = test_ctx();
    a.load_wallpaper_icons(&mut ctx);
    a.show_monitor();
    let landed = |a: &mut SettingsApp| {
        wake_until(a, "the icons land", |a| a.thumbing.is_none());
        let icon = a.thumbs.iter().find(|(b, _)| b.uri() == image).map(|(_, c)| c.clone());
        (settle(a), icon.expect("the glass row's icon"))
    };
    let first = landed(&mut a);
    let appearance = Page::Appearance.index();
    let colour = appearancepage::GLASS_COLOR;
    a.sheet.pages[appearance].set_combo(colour, 4);
    a.sheet_event(propsheet::Event::Page(appearance, form::Event::Changed(colour)));
    a.thumbs_follow_glass(&ctx);
    let then = landed(&mut a);
    assert_ne!(then.0, first.0, "the monitor's picture");
    assert!(then.1 != first.1, "the row's icon");
}

#[test]
fn a_users_picture_in_view_shows_its_thumbnail() {
    // Nothing is asked while another page is open or the row is scrolled away.
    let dir = scratch("picture-thumbs");
    let green = dir.join("green.png");
    let rgba: Vec<u8> = [0u8, 200, 0, 255].repeat(40 * 20);
    let thumb = reprisefs::thumbnails::Rgba { width: 40, height: 20, pixels: &rgba };
    std::fs::write(&green, reprisefs::thumbnails::encode(&thumb, &[]).unwrap()).unwrap();
    let mut a = app("picture-thumbs-app");
    let mut ctx = test_ctx();
    a.want.thumbnail_cache = false;
    a.waker = Some(repriseapp::waker());
    a.wallpapers = vec![green.clone()];
    a.load_wallpaper_icons(&mut ctx);
    a.open_page(Page::Mouse, None);
    a.ask_picture_thumbs(&ctx);
    assert!(a.picture_thumbs.is_none(), "Background is closed");
    a.open_page(Page::Background, None);
    let row = (0..).find(|&i| a.list_rows.row(i) == Some(backgroundpage::Row::Picture(0))).unwrap();
    let list = |a: &mut SettingsApp| match a.sheet.pages[Page::Background.index()]
        .control_mut(backgroundpage::WALLPAPER)
    {
        Some(form::Control::ListBox { list, icons }) => (list.clone(), icons[row].clone()),
        _ => panic!("the picture list"),
    };
    let scroll = |a: &mut SettingsApp, top: usize| {
        if let Some(list) =
            a.sheet.pages[Page::Background.index()].list_mut(backgroundpage::WALLPAPER)
        {
            list.top = top;
        }
    };
    scroll(&mut a, 0);
    a.ask_picture_thumbs(&ctx);
    assert!(a.picture_thumbs.is_none(), "the picture's row is out of view");
    scroll(&mut a, row);
    a.ask_picture_thumbs(&ctx);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !a.picture_icons.contains_key(&green) {
        assert!(std::time::Instant::now() < until, "no thumbnail came");
        a.wake();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let shown = list(&mut a).1.expect("a row icon");
    let px = crate::menuhost::list_icon_px(&ctx) as u32;
    assert_eq!((shown.width, shown.height), (px, px));
    assert!(shown.pixels.iter().all(|&p| p == 0xFF00_C800), "the picture's green fills the square");
    a.wallpapers.clear();
    a.fill_wallpapers();
    assert!(a.picture_icons.is_empty(), "a picture gone from the list");
}

#[test]
fn the_monitor_drops_the_old_looks_picture_when_the_look_changes_in_the_file() {
    // Classic has no picture of its own.
    let path = scratch("look-external").join("config.toml");
    let look = |i: &str| std::fs::write(&path, format!("[appearance]\ninterface = \"{i}\"\n"));
    look("glass").unwrap();
    let mut a = opened(path.clone());
    let shows_picture = |a: &mut SettingsApp| {
        for _ in 0..500 {
            a.wake();
            if a.listing.is_none() && a.decoding.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        match a.sheet.pages[Page::Background.index()].item(backgroundpage::MONITOR) {
            Some(it) => matches!(&it.control, form::Control::Monitor(Screen::Picture(_))),
            None => panic!("Background has a monitor"),
        }
    };
    a.want_preview();
    assert!(shows_picture(&mut a), "Glass's picture");
    look("classic").unwrap();
    a.config_changed();
    assert!(!shows_picture(&mut a), "Classic's plain colour");
    look("glass").unwrap();
    a.config_changed();
    assert!(shows_picture(&mut a), "Glass's picture again");
}

#[test]
fn a_picture_that_does_not_answer_blanks_the_monitor_and_holds_up_no_other() {
    let mut a = opened(scratch("hung-picture").join("config.toml"));
    let shows_picture = |a: &mut SettingsApp| {
        let page = &mut a.sheet.pages[Page::Background.index()];
        let monitor = page.control_mut(backgroundpage::MONITOR);
        matches!(monitor, Some(form::Control::Monitor(Screen::Picture(_))))
    };
    a.want.wallpaper = "reprise:ridges/dusk".into();
    a.show_monitor();
    settle(&mut a);
    assert!(shows_picture(&mut a));
    let (_share, answer) = std::sync::mpsc::channel();
    a.want.wallpaper = "/share/hung.png".into();
    a.decoding = Some((a.want.wallpaper.clone(), answer));
    a.preview_asked = Some(std::time::Instant::now());
    a.show_monitor();
    a.wake();
    assert!(shows_picture(&mut a), "the old one stays for a moment");
    a.preview_asked = Some(std::time::Instant::now() - crate::backgroundhost::PREVIEW_WAIT);
    a.wake();
    assert!(!shows_picture(&mut a));
    a.want.wallpaper = "reprise:tarn/blue".into();
    a.show_monitor();
    assert_eq!(settle(&mut a).as_deref(), Some("reprise:tarn/blue"));
}
