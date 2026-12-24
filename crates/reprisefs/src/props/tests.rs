use super::*;

#[test]
fn a_stopped_walk_gives_up() {
    let dir = tempfile::tempdir().expect("a temp dir");
    std::fs::write(dir.path().join("a"), "1234").expect("write");
    let go = AtomicBool::new(false);
    assert_eq!(
        folder_totals_unless(dir.path(), &go).map(|t| (t.files, t.size)),
        Some((1, 4))
    );
    let stop = AtomicBool::new(true);
    assert_eq!(folder_totals_unless(dir.path(), &stop), None);
}

#[test]
fn short_sizes_drop_the_byte_count() {
    assert_eq!(short_size(21_365_735_424), "19.9 GB");
    assert_eq!(short_size(1260), "1.24 KB");
    assert_eq!(short_size(512), "512 bytes");
}

#[test]
fn thousands_groups_by_threes_from_the_right() {
    assert_eq!(thousands(0), "0");
    assert_eq!(thousands(999), "999");
    assert_eq!(thousands(1_000), "1,000");
    assert_eq!(thousands(361_672), "361,672");
    assert_eq!(thousands(2_097_152), "2,097,152");
    assert_eq!(thousands(1_234_567_890), "1,234,567,890");
}

#[test]
fn sizes_and_counts_read_as_byte_counts() {
    assert_eq!(format_size(0), "0 bytes");
    assert_eq!(format_size(1), "1 byte");
    assert_eq!(format_size(1023), "1023 bytes");
    assert_eq!(format_size(1260), "1.24 KB (1,260 bytes)");
    assert_eq!(format_size(12_800), "12.5 KB (12,800 bytes)");
    assert_eq!(format_size(512_000), "500 KB (512,000 bytes)");
    assert_eq!(format_size(1_572_864), "1.50 MB (1,572,864 bytes)");
    assert_eq!(format_size(3 << 30), "3.00 GB (3,221,225,472 bytes)");
    assert_eq!(format_size(6_500), "6.35 KB (6,500 bytes)");
    assert_eq!(format_size(150_000), "147 KB (150,000 bytes)");
    assert_eq!(format_size(1_234_567), "1.18 MB (1,234,567 bytes)");
    assert_eq!(format_size(12_345_678), "11.8 MB (12,345,678 bytes)");
    assert_eq!(format_size(13_738_771), "13.2 MB (13,738,771 bytes)");
}

#[test]
fn a_folders_counts_read_as_the_delete_box_reads_its_count() {
    assert_eq!(format_contains(1, 0, false), "1 File, 0 Folders");
    assert_eq!(format_contains(0, 2, false), "0 Files, 2 Folders");
    assert_eq!(format_contains(5000, 1, false), "5000 Files, 1 Folder");
    assert_eq!(
        format_contains(1200, 1200, true),
        "At least 1200 Files, 1200 Folders"
    );
    let (_, question) = crate::bincap::delete_prompt(
        crate::bincap::ConfirmKind::Multiple,
        "",
        5000,
        false,
        crate::bincap::BinLack::None,
    );
    assert!(question.contains("these 5000 items"), "{question}");
}

#[test]
fn hidden_renames_a_name_that_is_not_utf8_by_its_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    let plain = t.path().join(std::ffi::OsStr::from_bytes(b"caf\xe9.txt"));
    let dotted = t.path().join(std::ffi::OsStr::from_bytes(b".caf\xe9.txt"));
    std::fs::write(&plain, "x").unwrap();
    let w = write_set(vec![plain.clone()], AttrMoves::default(), Some(true), false);
    assert_eq!(w.now, std::slice::from_ref(&dotted));
    assert!(dotted.exists());
    let w = write_set(
        vec![dotted.clone()],
        AttrMoves::default(),
        Some(false),
        false,
    );
    assert_eq!(w.now, std::slice::from_ref(&plain));
    assert!(plain.exists());
}

#[test]
fn hiding_adds_one_dot_and_showing_takes_it() {
    assert_eq!(hidden_name("notes.txt".as_ref(), true), ".notes.txt");
    assert_eq!(hidden_name(".notes.txt".as_ref(), true), ".notes.txt");
    assert_eq!(hidden_name(".notes.txt".as_ref(), false), "notes.txt");
    assert_eq!(hidden_name("notes.txt".as_ref(), false), "notes.txt");
}

#[test]
fn a_properties_rename_keeps_a_name_that_is_not_utf8_by_its_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let raw = |b: &[u8]| std::ffi::OsStr::from_bytes(b).to_os_string();
    let plain = Path::new("/d").join(raw(b"caf\xe9.txt"));
    let dotted = Path::new("/d").join(raw(b".caf\xe9.txt"));
    assert_eq!(
        rename_for(&plain, "caf\u{FFFD}", true, false, ".txt"),
        Ok(Some(raw(b".caf\xe9.txt")))
    );
    assert_eq!(
        rename_for(&dotted, "caf\u{FFFD}", false, false, ".txt"),
        Ok(Some(raw(b"caf\xe9.txt")))
    );
    assert_eq!(
        rename_for(&dotted, "caf\u{FFFD}", true, false, ".txt"),
        Ok(None)
    );
    assert_eq!(
        rename_for(&plain, "caf\u{FFFD}.txt", false, false, ""),
        Ok(None),
        "an extension shown is part of the name left as shown"
    );
}

#[test]
fn a_properties_rename_runs_the_rename_rules_on_a_retyped_name() {
    let p = Path::new("/d/notes.txt");
    assert_eq!(
        rename_for(p, "plans", false, false, ".txt"),
        Ok(Some("plans.txt".into()))
    );
    assert_eq!(
        rename_for(p, "plans", true, false, ".txt"),
        Ok(Some(".plans.txt".into()))
    );
    assert_eq!(rename_for(p, "  ", true, false, ".txt"), Ok(None));
    assert_eq!(
        rename_for(p, "notes", true, true, ".txt"),
        Ok(None),
        "a name the folder's list hides keeps its name"
    );
    let refused = rename_for(p, "a/b", false, false, ".txt");
    assert!(
        refused
            .as_ref()
            .is_err_and(|t| t.contains("cannot contain")),
        "a slash is refused with the rename text: {refused:?}"
    );
}

#[test]
fn type_names_and_defaults_come_from_mime_data() {
    assert_eq!(
        comment_of("<mime-type>\n  <comment>Plain text document</comment>\n  <comment xml:lang=\"uk\">x</comment>\n").as_deref(),
        Some("Plain text document")
    );
    assert_eq!(
        mime_description("application/zip").unwrap().as_deref(),
        Some("Compressed (zipped) Folder")
    );
    assert_eq!(generic_type_name(Path::new("/x/a.tar.gz")), "GZ File");
    assert_eq!(generic_type_name(Path::new("/x/Makefile")), "File");
    let list = "[Added Associations]\ntext/plain=nvim.desktop;\n[Default Applications]\ntext/plain=micro.desktop;vim.desktop\nimage/png=\n";
    assert_eq!(
        default_in_list(list, "text/plain").as_deref(),
        Some("micro.desktop")
    );
    assert_eq!(default_in_list(list, "image/png"), None);
    assert_eq!(default_in_list(list, "text/html"), None);
    assert!(prints(Some("text/plain"), true));
    assert!(!prints(Some("text/x-rust"), false));
    assert!(prints(Some("image/png"), true));
    assert!(prints(Some("application/pdf"), true));
    assert!(!prints(Some("application/zip"), true));
    assert!(!prints(None, true));
    let list = "[Added Associations]\ntext/plain=nvim.desktop;\n[Default Applications]\ntext/plain=micro.desktop;vim.desktop\nimage/png=eog.desktop\n";
    let out = with_default(list, "text/plain", "vim.desktop");
    assert_eq!(
        default_in_list(&out, "text/plain").as_deref(),
        Some("vim.desktop")
    );
    assert_eq!(
        default_in_list(&out, "image/png").as_deref(),
        Some("eog.desktop")
    );
    assert_eq!(
        out.matches("text/plain=").count(),
        2,
        "the association stays"
    );
    let out = with_default(list, "text/html", "firefox.desktop");
    assert_eq!(
        default_in_list(&out, "text/html").as_deref(),
        Some("firefox.desktop")
    );
    let out = with_default("", "text/html", "firefox.desktop");
    assert!(out.starts_with("[Default Applications]\ntext/html=firefox.desktop\n"));
}

#[test]
fn edits_keep_the_rest_of_the_list() {
    let list = "# mine\n\
                [Added Associations]\n\
                text/plain=nvim.desktop;\n\
                \n\
                [Default Applications]\n\
                image/png=eog.desktop\n\
                text/plain=micro.desktop\n\
                \n\
                [X-Unknown Section]\n\
                some=thing\n\
                [Removed Associations]\n\
                text/plain=gedit.desktop;\n";
    let edits = |e: &[(&str, Option<&str>)]| -> Vec<(String, Option<String>)> {
        e.iter()
            .map(|(m, id)| (m.to_string(), id.map(String::from)))
            .collect()
    };
    let set = with_edits(
        list,
        &edits(&[
            ("text/plain", Some("zed.desktop")),
            ("x-scheme-handler/https", Some("firefox.desktop")),
        ]),
    );
    assert_eq!(
        set,
        list.replace("text/plain=micro.desktop", "text/plain=zed.desktop")
            .replace(
                "\n\n[X-Unknown",
                "\nx-scheme-handler/https=firefox.desktop\n\n[X-Unknown"
            ),
        "replaced in place, the new type added at the section's end"
    );
    let dropped = with_edits(
        &set,
        &edits(&[
            ("x-scheme-handler/https", None),
            ("text/plain", Some("micro.desktop")),
        ]),
    );
    assert_eq!(dropped, list, "the round trip gives the file back");
    let restored = without_default(list, "text/plain");
    assert_eq!(default_in_list(&restored, "text/plain"), None);
    assert_eq!(
        restored
            .lines()
            .filter(|l| l.starts_with("text/plain="))
            .count(),
        2,
        "the added and removed associations stay"
    );
    assert_eq!(without_default("", "text/plain"), "");
}

/// A stat would hang on a dead mount: even a folder by that name opens as a file.
#[test]
fn open_file_asks_the_file_system_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let viewer = AppEntry {
        exec_line: "viewer %F".into(),
        ..app("viewer.desktop", &["image/svg+xml"])
    };
    assert_eq!(
        open_file(dir.path(), &viewer, "foot").unwrap(),
        Opening {
            argv: vec!["viewer".into(), dir.path().as_os_str().to_owned()],
            app: Some("viewer.desktop".parse().unwrap()),
            dir: None,
        },
        "in the program's app scope"
    );
}

#[test]
fn open_in_looks_up_the_types_default_program_and_runs_as_it() {
    let dir = tempfile::tempdir().unwrap();
    let song = dir.path().join("song.rtest");
    let other = dir.path().join("song.rtother");
    let db = apps::MimeDb::parse(["50:application/x-reprise-test:*.rtest\n"]);
    let player = AppEntry {
        exec_line: "player %f".into(),
        path: Some("/srv/music".into()),
        ..app("player.desktop", &["application/x-reprise-test"])
    };
    let open = |p: &Path| open_in(p, &db, std::slice::from_ref(&player), "foot").unwrap();
    assert_eq!(
        open(&song).unwrap(),
        Opening {
            argv: vec!["player".into(), song.clone().into_os_string()],
            app: Some("player.desktop".parse().unwrap()),
            dir: Some("/srv/music".into()),
        },
        "in the program's Path= folder"
    );
    assert_eq!(open(&other), None, "an unknown type has no program");
    let none = open_in(&song, &db, &[], "foot").unwrap();
    assert_eq!(none, None, "a known type no program takes has none either");
    let folder = open(dir.path()).unwrap();
    assert_eq!(folder.argv[0], "reprise-explorer");
    assert_eq!(folder.app, None);
}

fn app(id: &str, mimes: &[&str]) -> AppEntry {
    AppEntry {
        plain_name: None,
        name: id.into(),
        exec_line: String::new(),
        terminal: false,
        id: id.parse().unwrap(),
        icon: None,
        startup_wm_class: None,
        categories: Vec::new(),
        mime_types: mimes.iter().map(|m| m.to_string()).collect(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    }
}

fn pick<'a>(lists: &[&str], tree: &MimeTree, mime: &str, apps: &'a [AppEntry]) -> Option<&'a str> {
    let lists: Vec<MimeList> = lists.iter().map(|s| MimeList::parse(s)).collect();
    default_in_lists(&lists, tree, mime, apps).map(|i| apps[i].id.as_str())
}

#[test]
fn a_mime_cache_picks_the_default_before_name_order_unless_a_list_removes_it() {
    let tree = MimeTree::default();
    let mailto = "x-scheme-handler/mailto";
    let mut apps = vec![
        app("firefox_firefox.desktop", &[mailto]),
        app("thunderbird.desktop", &[mailto]),
        app("thunderbird_thunderbird.desktop", &[mailto]),
    ];
    apps[1].shown = false;
    let user = "[Added Associations]\ntext/plain=firefox_firefox.desktop\n";
    let system = "[MIME Cache]\nx-scheme-handler/mailto=gone.desktop;thunderbird.desktop;\n";
    let snaps = "[MIME Cache]\nx-scheme-handler/mailto=thunderbird_thunderbird.desktop;firefox_firefox.desktop;\n";
    assert_eq!(
        pick(&[user, system, snaps], &tree, mailto, &apps),
        Some("thunderbird.desktop"),
        "the first folder's cache, a NoDisplay entry too"
    );
    let snapped = [apps[0].clone(), apps[2].clone()];
    assert_eq!(
        pick(&[user, system, snaps], &tree, mailto, &snapped),
        Some("thunderbird_thunderbird.desktop"),
        "the first installed program the caches list, over the first by name"
    );
    let removed =
        "[Removed Associations]\nx-scheme-handler/mailto=thunderbird_thunderbird.desktop\n";
    assert_eq!(
        pick(&[removed, snaps], &tree, mailto, &snapped),
        Some("firefox_firefox.desktop"),
        "a removed program is not picked from a cache"
    );
    assert_eq!(
        pick(&[removed], &tree, mailto, &snapped[1..]),
        None,
        "nor by name"
    );
    assert_eq!(
        pick(&[user], &tree, mailto, &apps),
        Some("firefox_firefox.desktop"),
        "without a cache, the first shown by name"
    );
    let chosen = "[Default Applications]\nx-scheme-handler/mailto=firefox_firefox.desktop\n";
    assert_eq!(
        pick(&[chosen, system], &tree, mailto, &apps),
        Some("firefox_firefox.desktop"),
        "a chosen default wins"
    );
}

#[test]
fn a_removal_hides_a_lower_list_s_default_but_not_one_at_or_above_it() {
    let tree = MimeTree::default();
    let text = "text/plain";
    let apps = vec![
        app("gedit.desktop", &[text]),
        app("micro.desktop", &[text]),
        app("zed.desktop", &[text]),
    ];
    let removed = "[Removed Associations]\ntext/plain=gedit.desktop\n";
    let chosen = "[Default Applications]\ntext/plain=gedit.desktop\n";
    let system = format!("{chosen}[Added Associations]\ntext/plain=gedit.desktop;zed.desktop;\n");
    assert_eq!(
        pick(&[removed, &system], &tree, text, &apps),
        Some("zed.desktop"),
        "neither the lower default nor its added line brings gedit back"
    );
    assert_eq!(
        pick(&[&format!("{removed}{chosen}")], &tree, text, &apps),
        Some("gedit.desktop"),
        "a default in the removing list brings it back"
    );
    assert_eq!(
        pick(&[chosen, removed], &tree, text, &apps),
        Some("gedit.desktop"),
        "a default above the removal brings it back"
    );
    let added = "[Added Associations]\ntext/plain=gedit.desktop;\n";
    assert_eq!(
        pick(&[added, removed], &tree, text, &apps),
        Some("gedit.desktop"),
        "an add above the removal brings it back"
    );
    assert_eq!(
        pick(&[removed, added], &tree, text, &apps),
        Some("micro.desktop"),
        "an add below the removal does not"
    );
    let lists = [MimeList::parse(removed), MimeList::parse(chosen)];
    assert_eq!(chosen_in_lists(&lists, &tree, text, &apps), None);
}

#[test]
fn a_removed_program_made_the_default_wins_until_the_default_is_restored() {
    let tree = MimeTree::default();
    let text = "text/plain";
    let apps = vec![app("gedit.desktop", &[text]), app("micro.desktop", &[text])];
    let removing = "[Removed Associations]\ntext/plain=gedit.desktop;\n";
    let cache = "[MIME Cache]\ntext/plain=gedit.desktop;micro.desktop;\n";
    let chosen = with_default(removing, text, "gedit.desktop");
    assert_eq!(
        pick(&[&chosen, cache], &tree, text, &apps),
        Some("gedit.desktop"),
        "the Default line alone brings it back"
    );
    let restored = without_default(&chosen, text);
    assert_eq!(
        pick(&[&restored, cache], &tree, text, &apps),
        Some("micro.desktop"),
        "restored, the cache's next program"
    );
}

#[test]
fn a_type_s_own_default_never_falls_back_to_a_parent() {
    let tree = MimeTree::parse([""], ["text/calendar text/plain\n"]);
    let apps = vec![
        app("notepad.desktop", &["text/plain"]),
        app("calendar.desktop", &["text/calendar"]),
    ];
    let text = "[Default Applications]\ntext/plain=notepad.desktop\n";
    let lists = [MimeList::parse(text)];
    let own = |apps: &[AppEntry]| {
        own_default_in_lists(&lists, &tree, "text/calendar", apps).map(|i| apps[i].id.to_string())
    };
    assert_eq!(own(&apps).as_deref(), Some("calendar.desktop"));
    assert_eq!(own(&apps[..1]), None, "not the text editor");
    assert_eq!(
        pick(&[text], &tree, "text/calendar", &apps[..1]),
        Some("notepad.desktop")
    );
}

#[test]
fn a_chosen_default_is_only_one_a_default_applications_line_names() {
    let tree = MimeTree::parse([""], [""]);
    let apps = vec![
        app("files.desktop", &["application/zip"]),
        app("ark.desktop", &["application/zip"]),
    ];
    let chosen = |list: &str| {
        let lists = [MimeList::parse(list)];
        chosen_in_lists(&lists, &tree, "application/zip", &apps).map(|i| apps[i].id.to_string())
    };
    assert_eq!(chosen(""), None, "declaring the type is no choice");
    assert_eq!(
        chosen("[Added Associations]\napplication/zip=ark.desktop\n"),
        None
    );
    assert_eq!(
        chosen("[Default Applications]\napplication/zip=ark.desktop\n").as_deref(),
        Some("ark.desktop")
    );
}

fn in_terminal(id: &str, mimes: &[&str]) -> AppEntry {
    AppEntry {
        terminal: true,
        ..app(id, mimes)
    }
}

#[test]
fn a_script_that_opens_as_text_opens_in_a_program_with_a_window_that_declares_its_type() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, text: &str, mode| {
        let p = dir.path().join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    };
    let opener = |lists: &[(&str, &str)], path: &Path, mime, apps: &[AppEntry]| {
        let lists = lists.iter().map(|(p, t)| (t.to_string(), p.into()));
        let lists = Defaults::of(lists.collect(), Some(Path::new("/c")));
        let app = lists.opener(path, Some(mime), apps).expect("a program");
        app.id.stem().to_string()
    };
    let notepad = || app("reprise-notepad.desktop", &["text/plain"]);
    let py = file("a.py", "print()\n", 0o644);
    let (sh, python) = ("application/x-shellscript", "text/x-python");
    // The program for a type declared by one with a window, one in a terminal, both, none.
    let script = ["ide", "reprise-notepad", "ide", "reprise-notepad"];
    let data = ["ide", "vi", "ide", "reprise-notepad"];
    for (path, mime, want) in [
        (&py, python, script),
        (&file("b.py", "#!/bin/python\n", 0o644), python, script),
        (&file("a.js", "f()\n", 0o644), "text/javascript", script),
        (&file("a", "echo\n", 0o755), sh, script),
        (&file("a.json", "{}\n", 0o644), "application/json", data),
        (
            &file("a.ipynb", "{}\n", 0o644),
            "application/x-ipynb+json",
            data,
        ),
    ] {
        let (ide, vi) = (
            app("ide.desktop", &[mime]),
            in_terminal("vi.desktop", &[mime]),
        );
        let declared = [
            vec![ide.clone()],
            vec![vi.clone()],
            vec![vi, ide],
            Vec::new(),
        ];
        let got = declared.map(|mut apps| {
            apps.push(notepad());
            opener(&[], path, mime, &apps)
        });
        assert_eq!(got, want, "{path:?}");
    }

    let kate = || app("org.kde.kate.desktop", &["text/plain"]);
    let ide = || app("ide.desktop", &[python]);
    let vi = || in_terminal("vi.desktop", &[sh, python]);
    let own = |text| ("/c/mimeapps.list", text);
    let editor = own("[Default Applications]\ntext/plain=org.kde.kate.desktop\n");
    let apps = [vi(), ide(), kate(), notepad()];
    assert_eq!(opener(&[editor], &py, python, &apps), "ide");
    let apps = [vi(), kate(), notepad()];
    assert_eq!(opener(&[editor], &py, python, &apps), "org.kde.kate");
    let runs = AppEntry {
        exec_line: "wine start /ProgIDOpen pyfile %f".into(),
        ..ide()
    };
    let apps = [runs, notepad()];
    assert_eq!(opener(&[], &py, python, &apps), "reprise-notepad");

    let apps = [vi(), ide(), notepad()];
    let picked = own("[Default Applications]\ntext/x-python=vi.desktop\n");
    for mime in [python, "text/x-python3"] {
        assert_eq!(opener(&[], &py, mime, &apps), "ide", "{mime}");
        assert_eq!(opener(&[picked], &py, mime, &apps), "vi", "{mime}");
    }

    let ours = include_str!("../../../../data/reprise-mimeapps.list");
    let ours = ("/usr/share/applications/reprise-mimeapps.list", ours);
    let bare = file("a.sh", "echo\n", 0o644);
    let apps = [vi(), kate(), notepad(), app("xed.desktop", &["text/plain"])];
    assert_eq!(opener(&[ours], &bare, sh, &apps), "reprise-notepad");
    let theirs = (
        "/usr/share/applications/mimeapps.list",
        "[Default Applications]\napplication/x-shellscript=xed.desktop\n",
    );
    assert_eq!(opener(&[ours, theirs], &bare, sh, &apps), "xed");
}

#[test]
fn a_song_opens_in_a_player_before_the_browser_that_also_declares_it() {
    let app = |id: &str| app(id, &["audio/ogg", "audio/flac", "audio/webm"]);
    let ours = include_str!("../../../../data/reprise-mimeapps.list");
    let lists = vec![(ours.to_string(), "/usr/reprise-mimeapps.list".into())];
    let lists = Defaults::of(lists, None);
    for mime in ["audio/ogg", "audio/flac", "audio/webm"] {
        let opens = |apps: &[AppEntry]| {
            let i = lists.default_app(mime, apps);
            i.map(|i| apps[i].id.stem().to_string())
        };
        let both = [app("firefox.desktop"), app("mpv.desktop")];
        assert_eq!(opens(&both).as_deref(), Some("mpv"), "{mime}");
        assert_eq!(opens(&both[..1]).as_deref(), Some("firefox"), "{mime}");
        for player in [
            "org.gnome.Rhythmbox3",
            "org.kde.elisa",
            "org.gnome.Decibels",
        ] {
            let both = [app("firefox.desktop"), app(&format!("{player}.desktop"))];
            assert_eq!(opens(&both).as_deref(), Some(player), "{mime}");
        }
    }
}

#[test]
fn a_script_that_may_not_run_opens_in_notepad_unless_a_program_was_chosen_for_its_type_or_text() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = |name: &str, bytes: &[u8], mode| {
        let p = dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    };
    let script = file("a.sh", b"#!/bin/sh\n", 0o644);
    let library = file("lib.sh", b"f() { :; }\n", 0o644);
    let runs = file("run.sh", b"#!/bin/sh\n", 0o755);
    let sh = Some("application/x-shellscript");
    let apps = [
        in_terminal("vim.desktop", &["application/x-shellscript"]),
        app("reprise-notepad.desktop", &["text/plain"]),
        app("kate.desktop", &["text/plain"]),
    ];
    let opener = |list: &str, path: &Path, mime, apps: &[AppEntry]| {
        let lists = Defaults::from_lists(vec![MimeList::parse(list)]);
        (lists.opener(path, mime, apps)).map(|a| a.id.stem().to_string())
    };
    let notepad = Some("reprise-notepad".to_string());
    let vim = Some("vim".to_string());
    assert_eq!(opener("", &script, sh, &apps), notepad);
    assert_eq!(opener("", &script, None, &apps), notepad, "no type");
    let chosen = "[Default Applications]\napplication/x-shellscript=vim.desktop\n";
    assert_eq!(opener(chosen, &script, sh, &apps), vim);
    let text = "[Default Applications]\ntext/plain=kate.desktop\n";
    let kate = Some("kate".to_string());
    assert_eq!(opener(text, &script, sh, &apps), kate);
    let both = format!("{chosen}text/plain=kate.desktop\n");
    assert_eq!(opener(&both, &script, sh, &apps), vim);
    for (file, want) in [
        ("/c/mimeapps.list", &kate),
        ("/usr/mimeapps.list", &notepad),
    ] {
        let lists = Defaults::of(vec![(text.into(), file.into())], Some(Path::new("/c")));
        let got = lists.opener(&script, sh, &apps);
        assert_eq!(&got.map(|a| a.id.stem().to_string()), want, "{file}");
    }
    assert_eq!(opener("", &script, sh, &apps[..1]), vim, "no Notepad");
    assert_eq!(opener("", &library, sh, &apps), notepad, "with no #!");
    let bare = file("bare.sh", b"echo hi\n", 0o755);
    assert_eq!(
        opener("", &bare, sh, &apps),
        notepad,
        "nor one that may run"
    );
    assert_eq!(opener(chosen, &bare, sh, &apps), vim);
    let binary = file("tool.sh", b"\x7fELF", 0o644);
    assert_eq!(opener("", &binary, sh, &apps), vim, "no text");
    assert_eq!(opener("", &runs, sh, &apps), vim, "it may run");
    let runnable = Some("application/x-msdownload");
    assert_eq!(opener("", &script, runnable, &apps), None);

    let ours = include_str!("../../../../data/reprise-mimeapps.list");
    let with_own = |own: &str| {
        let lists = vec![
            (own.to_string(), "/c/mimeapps.list".into()),
            (ours.to_string(), "/usr/reprise-mimeapps.list".into()),
        ];
        let lists = Defaults::of(lists, Some(Path::new("/c")));
        let app = lists.opener(&script, sh, &apps);
        app.map(|a| a.id.stem().to_string())
    };
    assert_eq!(with_own(""), notepad);
    assert_eq!(
        with_own(text),
        kate,
        "the user's editor before Reprise's list"
    );
    let chosen = format!("{text}application/x-shellscript=reprise-notepad.desktop\n");
    assert_eq!(with_own(&chosen), notepad, "the user's choice for the type");
}

#[test]
fn a_script_opened_by_the_lists_alone_opens_in_an_editor_with_a_window_else_notepad() {
    let ours = include_str!("../../../../data/reprise-mimeapps.list");
    let tree = MimeTree::parse([""], ["text/x-python3 text/x-python\n"]);
    let notepad = || app("reprise-notepad.desktop", &["text/plain"]);
    for mime in [
        "application/x-shellscript",
        "text/x-shellscript",
        "application/x-perl",
        "text/x-perl",
        "text/x-python",
        "text/x-python3",
    ] {
        let apps = |more| {
            let declares = mime.trim_end_matches('3');
            [in_terminal("vi.desktop", &[declares]), notepad(), more]
        };
        let none = apps(app("other.desktop", &[]));
        let want = Some("reprise-notepad.desktop");
        assert_eq!(pick(&[ours], &tree, mime, &none), want, "{mime}");
        for (editor, want) in [
            ("org.kde.kate.desktop", "reprise-notepad.desktop"),
            ("geany.desktop", "geany.desktop"),
        ] {
            let apps = apps(app(editor, &["text/plain"]));
            assert_eq!(pick(&[ours], &tree, mime, &apps), Some(want), "{mime}");
        }
    }
    let python = "text/x-python";
    let apps = [app("org.thonny.Thonny.desktop", &[python]), notepad()];
    let own = "[Default Applications]\ntext/x-python=reprise-notepad.desktop\n";
    let picked = |lists: &[&str]| pick(lists, &tree, "text/x-python3", &apps).map(String::from);
    assert_eq!(
        picked(&[ours]).as_deref(),
        Some("org.thonny.Thonny.desktop")
    );
    let notepad_id = Some("reprise-notepad.desktop");
    assert_eq!(picked(&[own, ours]).as_deref(), notepad_id, "the pick");
    let ide = [app("ide.desktop", &["application/x-ruby"]), notepad()];
    let got = pick(&[ours], &tree, "application/x-ruby", &ide);
    assert_eq!(got, Some("ide.desktop"), "a type terminal editors leave");
}

#[test]
fn a_list_on_a_broken_mount_fails_the_read_and_a_missing_one_is_skipped() {
    let paths = [PathBuf::from("/user"), PathBuf::from("/system")];
    let read = |user: i32| {
        lists_unless_broken(&paths, move |p| match p.to_str() {
            Some("/user") => Err(std::io::Error::from_raw_os_error(user)),
            _ => Ok("system".to_string()),
        })
    };
    let system = Some(vec![("system".to_string(), paths[1].clone())]);
    assert_eq!(read(libc::ENOENT), system);
    assert_eq!(read(libc::EACCES), system);
    for broken in [
        libc::ENOTCONN,
        libc::EIO,
        libc::ESTALE,
        libc::ETIMEDOUT,
        libc::EHOSTDOWN,
        libc::ECONNABORTED,
    ] {
        assert_eq!(read(broken), None, "errno {broken} fails the read");
    }
}

const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

#[test]
fn a_type_s_own_programs_come_before_a_parent_s_default() {
    let tree = MimeTree::parse(
        ["application/x-pdf application/pdf\n"],
        [format!(
            "image/svg+xml application/xml\n\
             application/xml text/plain\n\
             {DOCX} application/zip\n\
             application/epub+zip application/zip\n\
             application/x-foo application/zip\n"
        )
        .as_str()],
    );
    let apps = vec![
        app("notepad.desktop", &["text/plain"]),
        app("viewer.desktop", &["image/svg+xml"]),
        app("ark.desktop", &["application/zip"]),
        app("writer.desktop", &[DOCX]),
        app("reader.desktop", &["application/epub+zip"]),
        app("inkscape.desktop", &[]),
        app("evince.desktop", &["application/x-pdf"]),
    ];
    let system =
        "[Default Applications]\napplication/xml=notepad.desktop\ntext/plain=notepad.desktop\n";
    let user = "[Default Applications]\napplication/zip=ark.desktop\n";
    let lists = [user, system];
    let at = |mime| pick(&lists, &tree, mime, &apps);
    assert_eq!(at("image/svg+xml"), Some("viewer.desktop"));
    assert_eq!(at("application/xml"), Some("notepad.desktop"));
    assert_eq!(at(DOCX), Some("writer.desktop"));
    assert_eq!(at("application/epub+zip"), Some("reader.desktop"));
    assert_eq!(
        at("application/x-foo"),
        Some("ark.desktop"),
        "a type with no program of its own takes its parent's default"
    );
    assert_eq!(
        at("application/pdf"),
        Some("evince.desktop"),
        "a program declaring an alias handles the type"
    );
    let added = "[Added Associations]\nimage/svg+xml=gone.desktop;inkscape.desktop;\n";
    assert_eq!(
        pick(&[added, user, system], &tree, "image/svg+xml", &apps),
        Some("inkscape.desktop"),
        "an added association comes before a declared type"
    );
    let by_alias = "[Default Applications]\napplication/x-pdf=notepad.desktop\n";
    assert_eq!(
        pick(&[by_alias], &tree, "application/pdf", &apps),
        Some("notepad.desktop"),
        "a default set under an alias beats the type's programs"
    );
}

#[test]
fn a_type_with_no_program_of_its_own_takes_its_parent_s_default() {
    let tree = MimeTree::parse([], ["text/x-python application/x-executable\n"]);
    let apps = vec![
        app("idle.desktop", &["text/x-python"]),
        app("mousepad.desktop", &["text/plain"]),
        app("zed.desktop", &[]),
    ];
    let user = "[Default Applications]\ntext/plain=zed.desktop\n";
    let gone = "[Default Applications]\ntext/x-python=gone.desktop\n";
    let system = "[Default Applications]\ntext/x-python=mousepad.desktop\n";
    assert_eq!(
        pick(&[user], &tree, "text/x-python", &apps[1..]),
        Some("zed.desktop"),
        "with no program of its own, the text/plain default"
    );
    assert_eq!(
        pick(&[user], &tree, "text/x-python", &apps),
        Some("idle.desktop"),
        "a program declaring the type beats the text/plain default"
    );
    assert_eq!(
        pick(&[gone, user, system], &tree, "text/x-python", &apps),
        Some("mousepad.desktop"),
        "the type's own default wins, skipping an id that is not installed"
    );
    assert_eq!(
        pick(&[], &tree, "text/x-python", &apps[1..]),
        Some("mousepad.desktop"),
        "without a default, a text/plain program"
    );
    assert_eq!(pick(&[user], &tree, "image/png", &apps), None);
}

#[test]
fn inspect_reads_a_file_and_a_folder() {
    let base = std::env::temp_dir().join(format!("reprise-props-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let sub = base.join("Reports").join("2026");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(base.join("Reports").join("a.txt"), "hello").unwrap();
    std::fs::write(sub.join("b.txt"), "hello world").unwrap();
    let notes = base.join(".notes.txt");
    std::fs::write(&notes, "12345").unwrap();
    let f = inspect(&notes, ".notes.txt", &[]).unwrap();
    assert!(!f.is_dir && f.hidden && !f.listed && !f.read_only);
    std::fs::write(base.join(".hidden"), "Reports\n").unwrap();
    let listed = glance(&base.join("Reports"), "Reports", &[]).unwrap();
    assert!(listed.hidden && listed.listed);
    std::fs::remove_file(base.join(".hidden")).unwrap();
    assert_eq!(f.size, 5);
    assert!(f.on_disk >= 5 || f.on_disk == 0);
    assert_eq!(f.location, base.to_string_lossy());
    assert!(f.contains.is_none() && f.modified.is_some_and(|t| t > 0));
    let d = inspect(&base.join("Reports"), "Reports", &[]).unwrap();
    assert!(d.is_dir);
    assert_eq!(d.type_name, "File Folder");
    assert_eq!(d.contains, Some((2, 1)));
    assert_eq!(d.size, 16);
    assert!(d.opens_with.is_none());
    let link = base.join("Shortcut to Reports");
    std::os::unix::fs::symlink(base.join("Reports"), &link).unwrap();
    let l = inspect(&link, "Shortcut to Reports", &[]).unwrap();
    assert_eq!(l.type_name, "Shortcut");
    std::fs::remove_dir_all(&base).unwrap();
    assert!(!l.is_dir && l.contains.is_none());
    assert_eq!(l.size, base.join("Reports").as_os_str().len() as u64);
    assert_eq!(l.description.as_deref(), Some("Reports"));
    let sc = l.launcher.expect("a symlink's keys");
    assert_eq!(sc.kind, crate::launcher::Kind::Symlink);
    assert_eq!(sc.target_type, "File Folder");
}

#[test]
fn a_web_link_is_an_internet_shortcut() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ex.desktop");
    crate::apps::write_launcher(
        &path,
        &crate::apps::link_text("Ex", "https://example.org/").unwrap(),
    )
    .unwrap();
    let f = glance(&path, "Ex", &[]).unwrap();
    assert_eq!(f.type_name, "Internet Shortcut");
    assert_eq!(f.description.as_deref(), Some("Ex"));
    assert!(f.is_shortcut && f.opens_with.is_none());
    let l = f.launcher.expect("a web link's keys");
    assert_eq!(l.kind, crate::launcher::Kind::Web);
    assert_eq!(l.fields()[0], "https://example.org/");
}

#[test]
fn an_untrusted_launcher_is_the_plain_file_it_lists_as() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let app = "[Desktop Entry]\nType=Application\nName=Terminal\nExec=foot\n";
    let plain = dir.path().join("plain.desktop");
    std::fs::write(&plain, app).unwrap();
    let trusted = dir.path().join("app.desktop");
    crate::apps::write_launcher(&trusted, app).unwrap();
    let db = MimeDb::empty();
    let listed = |p: &Path| crate::listing::item_at(p, &db).kind;
    for mode in [0o644, 0o755] {
        std::fs::set_permissions(&plain, std::fs::Permissions::from_mode(mode)).unwrap();
        let f = glance_in(
            &plain,
            "plain.desktop",
            &[],
            &db,
            Some(&Defaults::default()),
        )
        .unwrap();
        assert!(!f.is_shortcut, "mode {mode:o}");
        assert_eq!((f.launcher, f.description), (None, None));
        assert_eq!(f.type_name, listed(&plain));
        assert_ne!(f.type_name, crate::listing::shortcut_text());
    }
    let f = glance_in(&trusted, "Terminal", &[], &db, Some(&Defaults::default())).unwrap();
    assert!(f.is_shortcut && f.launcher.is_some());
    assert_eq!(f.type_name, listed(&trusted));
}

#[test]
fn a_set_adds_up_its_items_and_names_what_they_share() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path();
    std::fs::write(base.join("a.txt"), "12345678").unwrap();
    std::fs::write(base.join("b.txt"), "1234").unwrap();
    std::fs::create_dir_all(base.join("Reports/old")).unwrap();
    std::fs::write(base.join("Reports/x.txt"), "123").unwrap();
    let a = inspect(&base.join("a.txt"), "a", &[]).unwrap();
    let b = inspect(&base.join("b.txt"), "b", &[]).unwrap();
    let files = glance_set(&[a.clone(), b.clone()]);
    assert_eq!((files.files, files.folders, files.size), (2, 0, 12));
    assert!(!files.has_dir && !files.walking);
    assert_eq!(files.count_text(), "2 Files, 0 Folders");
    assert_eq!(files.type_text(), format!("All of type {}", a.type_name));
    let loc = base.to_string_lossy();
    assert_eq!(
        files.location_text(crate::netshare::shown_path),
        format!("All in {loc}")
    );
    assert_eq!((files.read_only, files.hidden), (Some(false), Some(false)));

    let reports = glance(&base.join("Reports"), "Reports", &[]).unwrap();
    let mut mixed = glance_set(&[a.clone(), reports.clone()]);
    assert!(mixed.has_dir && mixed.walking);
    assert_eq!((mixed.files, mixed.folders), (1, 1));
    mixed.add_totals(folder_totals(&base.join("Reports")));
    assert!(!mixed.walking);
    assert_eq!(mixed.count_text(), "2 Files, 2 Folders");
    assert_eq!(mixed.size, 11);
    assert_eq!(mixed.type_text(), "Multiple Types");
    let walked = inspect(&base.join("Reports"), "Reports", &[]).unwrap();
    assert_eq!(
        glance_set(&[a.clone(), walked]),
        mixed,
        "inspect walks up front"
    );

    let x = inspect(&base.join("Reports/x.txt"), "x", &[]).unwrap();
    assert_eq!(
        glance_set(&[a.clone(), x]).location_text(crate::netshare::shown_path),
        "Various Folders"
    );

    set_read_only(&base.join("b.txt"), true).unwrap();
    let b = glance(&base.join("b.txt"), "b", &[]).unwrap();
    assert_eq!(glance_set(&[a.clone(), b.clone()]).read_only, None);

    if a.robots.is_some() {
        assert_eq!(
            glance_set(&[a.clone(), b.clone()]).robots,
            Some([Some(true), Some(true)])
        );
        crate::meta::set_robots(&base.join("b.txt"), crate::meta::BACKUP, false).unwrap();
        let b = glance(&base.join("b.txt"), "b", &[]).unwrap();
        assert_eq!(glance_set(&[a, b]).robots, Some([None, Some(true)]));
    }
}

#[test]
fn a_set_holds_a_program_only_with_a_launcher_or_a_link_to_one() {
    let t = tempfile::tempdir().unwrap();
    let at = |n: &str| t.path().join(n);
    std::fs::write(at("a.txt"), "x").unwrap();
    std::fs::write(at("run"), "#!/bin/sh\n").unwrap();
    set_executable(&at("run"), true).unwrap();
    let app = "[Desktop Entry]\nType=Application\nName=App\nExec=true\n";
    crate::apps::write_launcher(&at("app.desktop"), app).unwrap();
    std::os::unix::fs::symlink("a.txt", at("to-text")).unwrap();
    std::os::unix::fs::symlink("run", at("to-program")).unwrap();
    std::os::unix::fs::symlink(".", at("to-folder")).unwrap();
    let programs = |names: &[&str]| {
        let items: Vec<_> = (names.iter())
            .map(|n| glance(&at(n), n, &[]).unwrap())
            .collect();
        glance_set(&items).has_program
    };
    assert!(!programs(&["a.txt", "to-text", "to-folder"]));
    assert!(programs(&["a.txt", "to-program"]));
    assert!(programs(&["app.desktop", "to-text"]));
}

#[test]
fn only_the_sheet_of_one_file_looks_for_the_driver_of_its_drive() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("a.txt");
    std::fs::write(&file, "a").unwrap();
    let db = apps::mime_globs();
    DRIVER_ASKED.set(Some(0));
    glance_among(&file, "a.txt", &[], &db, None).unwrap();
    let among = DRIVER_ASKED.get();
    let alone = glance_in(&file, "a.txt", &[], &db, None).unwrap();
    let asked = DRIVER_ASKED.replace(None);
    assert_eq!((among, asked), (Some(0), Some(1)));
    assert!(!alone.can_set_executable, "the drive keeps no modes");
}

#[test]
fn attribute_changes_read_as_one_line() {
    let line = |read_only, hidden, backup, index| {
        let moves = AttrMoves {
            read_only,
            backup,
            index,
            ..Default::default()
        };
        moves.verbs(hidden)
    };
    let (on, off) = (Some(true), Some(false));
    assert_eq!(line(None, on, None, None), "hide");
    assert_eq!(line(on, on, None, off), "set read-only, hide, unset index");
    assert_eq!(
        line(off, off, off, on),
        "unset read-only, unhide, unset archive, set index"
    );
    assert_eq!(line(None, None, on, None), "set archive");
    assert!(AttrMoves::default().is_empty());
}

#[test]
fn glance_in_types_the_file_from_the_given_tables() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("song.rtest");
    std::fs::write(&file, "x").unwrap();
    let db = apps::MimeDb::parse(["50:application/x-reprise-test:*.rtest\n"]);
    let player = AppEntry {
        plain_name: None,
        name: "Player".into(),
        exec_line: "player %f".into(),
        terminal: false,
        id: "player.desktop".parse().unwrap(),
        icon: None,
        startup_wm_class: None,
        categories: Vec::new(),
        mime_types: vec!["application/x-reprise-test".into()],
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    };
    // glance_in types from the memo; read the description first, as a host does.
    assert_eq!(db.description("application/x-reprise-test"), None);
    let f = glance_in(&file, "song", &[player], &db, Some(&Defaults::default())).unwrap();
    assert_eq!(f.opens_with.as_deref(), Some("Player"));
    assert_eq!(f.type_name, "RTEST File");
}

#[test]
fn a_kind_no_program_opens_keeps_its_opens_with_line_and_a_name_that_tells_none_has_none() {
    let dir = tempfile::tempdir().unwrap();
    let db = apps::MimeDb::parse(["50:application/x-reprise-test:*.rtest\n"]);
    let file = |name: &str| {
        let p = dir.path().join(name);
        std::fs::write(&p, "x").unwrap();
        glance_in(&p, name, &[], &db, Some(&Defaults::default())).unwrap()
    };
    let typed = file("song.rtest");
    assert_eq!(typed.opens_with.as_deref(), Some("No program chosen"));
    assert_eq!(typed.opens_with_icon, None);
    assert_eq!(
        file("blob.zzq").opens_with.as_deref(),
        Some("No program chosen"),
        "a choice is kept by the ending"
    );
    assert_eq!(file("blob").opens_with, None, "no kind to keep one for");
}

#[test]
fn a_typed_files_opens_with_is_blank_until_the_hosts_lists_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("song.rtest");
    std::fs::write(&file, "x").unwrap();
    let db = apps::MimeDb::parse(["50:application/x-reprise-test:*.rtest\n"]);
    let player = [app("player.desktop", &["application/x-reprise-test"])];
    let unread = glance_in(&file, "song", &player, &db, None).unwrap();
    assert_eq!(unread.opens_with.as_deref(), Some(""));
    assert_eq!(unread.opens_with_icon, None);
    let read = glance_in(&file, "song", &player, &db, Some(&Defaults::default())).unwrap();
    assert_eq!(read.opens_with.as_deref(), Some("player.desktop"));
}

#[test]
fn a_local_files_glance_reads_nothing_under_a_home_that_does_not_answer() {
    const INSIDE: &str = "REPRISE_PROPS_STOPPED_HOME_TEST";
    if std::env::var_os(INSIDE).is_none() {
        crate::testfs::in_own_namespace(
            "props::tests::a_local_files_glance_reads_nothing_under_a_home_that_does_not_answer",
            INSIDE,
        );
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: the child runs this one test, and no other thread reads the environment.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_CONFIG_HOME", home.join(".config"));
        std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));
    }
    let system = t.path().join("system");
    let described = system.join("mime/application/x-reprise-test.xml");
    std::fs::create_dir_all(described.parent().unwrap()).unwrap();
    let xml = "<mime-type type=\"application/x-reprise-test\">\n<comment>RTEST File</comment>\n";
    std::fs::write(&described, xml).unwrap();
    // SAFETY: as above.
    unsafe { std::env::set_var("XDG_DATA_DIRS", &system) };
    let local = t.path().join("local");
    std::fs::create_dir_all(&local).unwrap();
    let file = local.join("song.rtest");
    std::fs::write(&file, "x").unwrap();
    let entry = local.join("tool.desktop");
    let text = "[Desktop Entry]\nType=Application\nName=Tool\nExec=true\n";
    std::fs::write(&entry, text).unwrap();
    let Some(stopped) = crate::testfs::StoppedMount::over(&home) else {
        return;
    };
    let db = apps::MimeDb::parse(["50:application/x-reprise-test:*.rtest\n"]);
    let player = vec![app("player.desktop", &["application/x-reprise-test"])];
    let read = crate::testfs::within(move || {
        let d = Defaults::default();
        let glance = |p: &Path, name| glance_in(p, name, &player, &db, Some(&d)).unwrap();
        (
            glance(&file, "song").opens_with,
            glance(&entry, "tool.desktop").launcher,
        )
    });
    assert_eq!(read, (Some("player.desktop".into()), None));
    drop(stopped);
}

#[test]
fn a_type_only_homes_database_describes_is_blank_until_it_is_read() {
    const INSIDE: &str = "REPRISE_PROPS_HOME_TYPE_TEST";
    if std::env::var_os(INSIDE).is_none() {
        crate::testfs::in_own_namespace(
            "props::tests::a_type_only_homes_database_describes_is_blank_until_it_is_read",
            INSIDE,
        );
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let home = t.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    // SAFETY: the child runs this one test, and no other thread reads the environment.
    unsafe {
        std::env::set_var("HOME", &home);
        std::env::set_var("XDG_DATA_HOME", home.join(".local/share"));
        std::env::set_var("XDG_DATA_DIRS", t.path().join("system"));
    }
    let local = t.path().join("local");
    std::fs::create_dir_all(&local).unwrap();
    let file = local.join("notes.rhome");
    std::fs::write(&file, "x").unwrap();
    let link = local.join("link");
    std::os::unix::fs::symlink("notes.rhome", &link).unwrap();
    let db = std::sync::Arc::new(apps::MimeDb::parse([
        "50:application/x-reprise-home:*.rhome\n",
    ]));
    let mime = "application/x-reprise-home";
    let glance = |db: &apps::MimeDb, file: &Path| {
        let f = glance_in(file, "notes", &[], db, Some(&Defaults::default())).unwrap();
        let target = f.launcher.map(|l| l.target_type);
        (f.type_name, target, f.describing)
    };
    let Some(stopped) = crate::testfs::StoppedMount::over(&home) else {
        return;
    };
    let unread = {
        let (db, file, link) = (db.clone(), file.clone(), link.clone());
        crate::testfs::within(move || [glance(&db, &file), glance(&db, &link)])
    };
    let pending = Some(mime.to_string());
    assert_eq!(
        unread[0],
        (String::new(), None, pending.clone()),
        "a blank Type"
    );
    let shortcut = crate::listing::shortcut_text();
    let blank_target = (shortcut.clone(), Some(String::new()), pending);
    assert_eq!(unread[1], blank_target, "a blank Target type");
    drop(stopped);

    let described = home.join(".local/share/mime/application/x-reprise-home.xml");
    std::fs::create_dir_all(described.parent().unwrap()).unwrap();
    let xml = "<mime-type type=\"application/x-reprise-home\">\n<comment>Home Notes</comment>\n";
    std::fs::write(&described, xml).unwrap();
    assert_eq!(db.description(mime).as_deref(), Some("Home Notes"));
    let notes = "Home Notes".to_string();
    assert_eq!(
        glance(&db, &file),
        (notes.clone(), None, None),
        "the read is kept"
    );
    assert_eq!(glance(&db, &link), (shortcut, Some(notes), None));
}

#[test]
fn a_symlink_to_a_document_shows_what_opens_its_target() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("song.rtest"), "x").unwrap();
    let link = dir.path().join("Song");
    std::os::unix::fs::symlink("song.rtest", &link).unwrap();
    let db = apps::MimeDb::parse(["50:application/x-reprise-test:*.rtest\n"]);
    let player = AppEntry {
        plain_name: None,
        name: "Player".into(),
        exec_line: "player %f".into(),
        terminal: false,
        id: "player.desktop".parse().unwrap(),
        icon: Some("audio-player".into()),
        startup_wm_class: None,
        categories: Vec::new(),
        mime_types: vec!["application/x-reprise-test".into()],
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    };
    // glance_in types from the memo; read the description first, as a host does.
    assert_eq!(db.description("application/x-reprise-test"), None);
    let f = glance_in(&link, "Song", &[player], &db, Some(&Defaults::default())).unwrap();
    assert_eq!(f.type_name, "Shortcut");
    assert_eq!(f.opens_with.as_deref(), Some("Player"));
    assert_eq!(f.opens_with_icon.as_deref(), Some("audio-player"));
    assert_eq!(f.description, None);
    let l = f.launcher.expect("a symlink's keys");
    assert_eq!(l.kind, crate::launcher::Kind::Symlink);
    assert_eq!(l.target_type, "RTEST File");
    let bare = glance_in(&link, "Song", &[], &db, Some(&Defaults::default())).unwrap();
    assert_eq!(bare.opens_with, None);
    assert_eq!(bare.description.as_deref(), Some("song.rtest"));
}

#[test]
fn an_executable_script_opens_with_nothing_and_is_described_by_its_name() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("hi.sh");
    std::fs::write(&f, "#!/bin/sh\n").unwrap();
    let db = apps::MimeDb::parse(["50:application/x-shellscript:*.sh\n"]);
    let editor = AppEntry {
        plain_name: None,
        name: "Editor".into(),
        exec_line: "editor %f".into(),
        terminal: false,
        id: "editor.desktop".parse().unwrap(),
        icon: Some("text-editor".into()),
        startup_wm_class: None,
        categories: Vec::new(),
        mime_types: vec!["application/x-shellscript".into()],
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    };
    let apps = [editor];
    std::fs::set_permissions(&f, PermissionsExt::from_mode(0o644)).unwrap();
    let plain = glance_in(&f, "hi", &apps, &db, Some(&Defaults::default())).unwrap();
    assert_eq!(plain.opens_with.as_deref(), Some("Editor"));
    assert_eq!(plain.description, None);
    std::fs::set_permissions(&f, PermissionsExt::from_mode(0o755)).unwrap();
    let program = glance_in(&f, "hi", &apps, &db, Some(&Defaults::default())).unwrap();
    assert_eq!(program.opens_with, None);
    assert_eq!(program.opens_with_icon, None);
    assert_eq!(program.description.as_deref(), Some("hi"));
}

#[test]
fn read_only_clears_and_restores_the_write_bits() {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().join(format!("reprise-attrs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let f = base.join("a.txt");
    std::fs::write(&f, "x").unwrap();
    std::fs::set_permissions(&f, PermissionsExt::from_mode(0o644)).unwrap();
    set_read_only(&f, true).unwrap();
    let mode = || std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(), 0o444);
    assert!(inspect(&f, "a", &[]).unwrap().read_only);
    set_read_only(&f, false).unwrap();
    assert_eq!(mode(), 0o644);
    assert!(!inspect(&f, "a", &[]).unwrap().read_only);
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn executable_sets_execute_where_a_class_can_read_and_clears_all() {
    use std::os::unix::fs::PermissionsExt;
    let base = std::env::temp_dir().join(format!("reprise-exec-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let f = base.join("hi.sh");
    std::fs::write(&f, "#!/bin/sh\n").unwrap();
    let mode = || std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
    for (from, want) in [
        (0o644, 0o755),
        (0o640, 0o750),
        (0o600, 0o700),
        (0o604, 0o705),
    ] {
        std::fs::set_permissions(&f, PermissionsExt::from_mode(from)).unwrap();
        let info = inspect(&f, "hi", &[]).unwrap();
        assert!(!info.executable && info.can_set_executable, "{from:o}");
        set_executable(&f, true).unwrap();
        assert_eq!(mode(), want, "{from:o} made executable");
        assert!(inspect(&f, "hi", &[]).unwrap().executable);
        set_executable(&f, false).unwrap();
        assert_eq!(mode(), from, "{want:o} made not executable");
    }
    let moves = AttrMoves {
        executable: Some(true),
        ..Default::default()
    };
    write_item(&f, &moves, None, false).unwrap();
    assert_eq!(mode(), 0o705, "write_item writes the Executable move");
    let folder = inspect(&base, "base", &[]).unwrap();
    assert!(!folder.executable && !folder.can_set_executable, "a folder");
    std::fs::remove_dir_all(&base).unwrap();
}

/// In a sticky folder only the owner of the file or the folder renames it.
#[test]
fn read_only_and_hidden_are_fixed_where_this_user_cannot_change_them() {
    use std::fs;
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    if me == 0 {
        eprintln!("SKIPPED: root changes every file");
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("a.txt");
    fs::write(&file, "x").unwrap();
    let fixed = |path: &Path| glance(path, "a", &[]).unwrap().fixed;
    assert_eq!(fixed(&file), Fixed::default());
    assert!(
        can_set_hidden(&file, me + 1, false),
        "anyone in the folder renames"
    );
    let mode = |m| fs::set_permissions(t.path(), fs::Permissions::from_mode(m)).unwrap();
    mode(0o1777);
    assert!(
        can_set_hidden(&file, me + 1, false),
        "the folder is this user's"
    );
    mode(0o555);
    let shut = fixed(&file);
    mode(0o755);
    assert_eq!((shut.read_only, shut.hidden), (false, true));
    let theirs = fixed(Path::new("/etc/passwd"));
    assert_eq!((theirs.read_only, theirs.hidden), (true, true));
    let on = |remote, read_only| Mount {
        remote,
        read_only,
        ..Mount::default()
    };
    assert!(!can_set_mode(me + 1, on(false, false)));
    assert!(
        can_set_mode(me + 1, on(true, false)),
        "a server's owner numbers do not say who may"
    );
    assert!(!can_set_mode(me, on(true, true)));
    let tmp = fs::metadata("/tmp").unwrap();
    if tmp.mode() & libc::S_ISVTX != 0 && tmp.uid() != me {
        let other = Path::new("/tmp/a.txt");
        assert!(
            !can_set_hidden(other, me + 1, false),
            "sticky, and neither is this user's"
        );
        assert!(
            can_set_hidden(other, me + 1, true),
            "the folder's list hides it"
        );
    }
}

#[test]
fn a_folder_that_may_not_be_opened_is_denied_and_one_below_makes_the_totals_a_floor() {
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let shut = t.path().join("shut");
    fs::create_dir(&shut).unwrap();
    fs::write(shut.join("a.txt"), "x").unwrap();
    fs::write(t.path().join("b.txt"), "x").unwrap();
    let mode = |m| fs::set_permissions(&shut, fs::Permissions::from_mode(m)).unwrap();
    mode(0o000);
    let readable = fs::read_dir(&shut).is_ok();
    let (own, over) = (folder_totals(&shut), folder_totals(t.path()));
    let picked = [shut.clone(), t.path().join("b.txt")];
    let set = set_totals_unless(&picked, &AtomicBool::new(false)).unwrap();
    mode(0o444);
    let listed = folder_totals(&shut);
    mode(0o755);
    if readable {
        eprintln!("SKIPPED: root opens every folder");
        return;
    }
    assert!(own.denied && !own.partial && own.files == 0);
    assert!(!over.denied && over.partial);
    assert_eq!((over.files, over.folders), (1, 1));
    assert!(set.partial, "of several items one may not be opened");
    assert!(
        listed.partial && !listed.denied,
        "its names list, their sizes do not"
    );
    let whole = folder_totals(t.path());
    assert!(!whole.partial && whole.files == 2);
}

#[test]
fn the_executable_box_greys_off_the_users_files_and_on_mounts_that_cannot_take_it() {
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    let mine = Mount::default();
    assert!(can_set_executable(me, mine));
    if me != 0 {
        assert!(!can_set_executable(me + 1, mine), "another user's file");
    }
    let remote = Mount {
        remote: true,
        ..mine
    };
    assert!(
        can_set_executable(me + 1, remote),
        "a server's owner numbers do not say who may"
    );
    for mount in [
        Mount {
            read_only: true,
            ..mine
        },
        Mount {
            noexec: true,
            ..mine
        },
        Mount {
            fixed_modes: true,
            ..mine
        },
    ] {
        assert!(!can_set_executable(me, mount), "{mount:?}");
    }
    assert!(
        !Mount::of(&std::env::temp_dir()).fixed_modes,
        "the temp folder keeps modes"
    );
}

#[test]
fn a_fuseblk_mount_is_found_by_its_device_with_its_source_and_mount_point() {
    let info = "\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
40 22 7:0 / /run/media/u/My\\040Disk rw,relatime shared:20 - fuseblk /dev/loop0 rw,user_id=0
42 22 0:54 / /srv/ssh rw,relatime shared:22 - fuse.sshfs h:/ rw,user_id=1000,group_id=1000
";
    assert_eq!(
        fuseblk_mount(info, 7, 0),
        Some(("/dev/loop0".into(), "/run/media/u/My Disk".into()))
    );
    assert_eq!(fuseblk_mount(info, 0, 54), None, "sshfs");
    assert_eq!(fuseblk_mount(info, 259, 2), None, "ext4");
    assert_eq!(fuseblk_mount(info, 0, 99), None, "a device not listed");
}

#[test]
fn an_ntfs3g_mount_keeps_modes_only_when_asked_for_permissions_or_acl() {
    let (src, dst) = ("/dev/sdb1", "/srv/disk");
    for (args, keeps) in [
        (&["ntfs-3g", "-o", "uid=1000,gid=1000", src, dst][..], false),
        (&["ntfs-3g", "-o", "rw,permissions", src, dst][..], true),
        (&["mount.ntfs", src, dst, "-o", "acl"][..], true),
        (&["ntfs-3g", "-opermissions", src, dst][..], true),
        (
            &["ntfs-3g", "-o", "permissions", src, "/srv/other"][..],
            false,
        ),
        (
            &["ntfs-3g", "-o", "permissions", "/dev/sdc1", dst][..],
            false,
        ),
    ] {
        assert_eq!(keeps_modes(args, src, dst), keeps, "{args:?}");
    }
}

#[test]
fn the_hidden_tree_lists_names_and_never_renames() {
    let base = tempfile::tempdir().unwrap();
    let tree = base.path().join("tree");
    let outside = base.path().join("outside");
    let deep = tree.join("sub").join("deep");
    let git = tree.join(".git");
    for d in [&deep, &git, &outside] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::fs::write(tree.join("a.txt"), "x").unwrap();
    std::fs::write(tree.join(".config"), "x").unwrap();
    std::fs::write(deep.join("b.txt"), "x").unwrap();
    std::fs::write(git.join("HEAD"), "x").unwrap();
    std::fs::write(outside.join("d.txt"), "x").unwrap();
    std::fs::write(tree.join("sub").join(".hidden"), "keep me\n").unwrap();
    std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();
    let list = |d: &Path| std::fs::read_to_string(d.join(".hidden")).ok();

    set_hidden_tree(&tree, true).unwrap();
    assert_eq!(list(&tree).as_deref(), Some("a.txt\nlink\nsub\n"));
    assert_eq!(list(&tree.join("sub")).as_deref(), Some("keep me\ndeep\n"));
    assert_eq!(list(&deep).as_deref(), Some("b.txt\n"));
    assert_eq!(list(&git), None, "a dotted folder is not entered");
    assert_eq!(list(&outside), None, "a linked folder is not entered");
    assert!(crate::hidden::is_hidden(&deep.join("b.txt")));
    assert!(
        !crate::hidden::is_hidden(&tree),
        "the folder is left to its rename"
    );
    set_hidden_tree(&tree, true).unwrap();
    assert_eq!(
        list(&deep).as_deref(),
        Some("b.txt\n"),
        "hiding twice lists once"
    );

    set_hidden_tree(&tree, false).unwrap();
    assert_eq!(list(&tree), None);
    assert_eq!(list(&deep), None);
    assert_eq!(list(&tree.join("sub")).as_deref(), Some("keep me\n"));
    for p in [tree.join(".config"), git.join("HEAD"), deep.join("b.txt")] {
        assert!(p.exists(), "{} keeps its name", p.display());
    }
    assert_eq!(std::fs::read_dir(&git).unwrap().count(), 1);

    let file = base.path().join("f.txt");
    std::fs::write(&file, "x").unwrap();
    set_hidden_tree(&file, true).unwrap();
    assert_eq!(list(base.path()), None, "a file has nothing under it");
}

#[test]
fn a_tree_write_names_the_folder_whose_listing_breaks_off_and_leaves_what_is_in_it() {
    use std::os::unix::fs::MetadataExt;
    let base = tempfile::tempdir().unwrap();
    let tree = base.path().join("tree");
    let (broken, sound) = (tree.join("a/broken"), tree.join("a/sound"));
    for d in [&broken, &sound] {
        std::fs::create_dir_all(d).unwrap();
        for n in ["a.txt", "b.txt"] {
            std::fs::write(d.join(n), "x").unwrap();
        }
    }
    let shut = |p: &Path| std::fs::metadata(p).unwrap().permissions().readonly();
    crate::ops::BREAKS_OFF.set(Some(std::fs::metadata(&broken).unwrap().ino()));
    let hidden = set_hidden_tree(&tree, true);
    let locked = set_read_only_tree(&tree, true);
    let index = AttrMoves {
        index: Some(false),
        ..Default::default()
    };
    let indexed = write_attrs(&tree, &index, true);
    crate::ops::BREAKS_OFF.set(None);
    let was = (shut(&broken.join("a.txt")), shut(&broken.join("b.txt")));
    let went = shut(&sound.join("a.txt"));
    let listed = |d: &Path| d.join(".hidden").exists();
    let lists = (listed(&broken), listed(&sound));
    set_read_only_tree(&tree, false).unwrap();
    for e in [hidden, locked, indexed].map(Result::unwrap_err) {
        assert!(e.to_string().starts_with("a/broken: "), "{e}");
    }
    assert_eq!(was, (false, false), "none of the broken folder's files");
    assert!(went, "the walk goes on past it");
    assert_eq!(lists, (false, true));
}

#[test]
fn a_tree_write_goes_on_past_what_it_cannot_change_and_says_how_much_that_is() {
    use std::os::unix::fs::PermissionsExt;
    let lock = AttrMoves {
        read_only: Some(true),
        ..Default::default()
    };
    for (shut, said) in [
        (&["a"][..], "a: Access is denied"),
        (
            &["a", "b", "c"],
            "3 items in it could not be changed, the first of them",
        ),
    ] {
        let t = tempfile::tempdir().unwrap();
        let tree = t.path().join("tree");
        let good = tree.join("good/in.txt");
        std::fs::create_dir_all(tree.join("good")).unwrap();
        std::fs::write(&good, "x").unwrap();
        for name in shut {
            std::fs::create_dir(tree.join(name)).unwrap();
            std::fs::set_permissions(tree.join(name), PermissionsExt::from_mode(0o000)).unwrap();
        }
        let readable = std::fs::read_dir(tree.join("a")).is_ok();
        let written = write_item(&tree, &lock, Some(true), true);
        let done = std::fs::metadata(&good).unwrap().permissions().readonly();
        let _ = set_read_only_tree(&tree, false);
        if readable {
            eprintln!("this user opens a folder of mode 0");
            return;
        }
        assert!(done, "the good file is read-only");
        let why = reprisekit::ioerr::why(&written.unwrap_err());
        assert!(why.starts_with(said), "{why}");
        assert!(why.ends_with(": Access is denied"), "{why}");
    }
}

#[test]
fn a_tree_write_enters_no_link_that_takes_a_listed_folders_place() {
    use std::os::unix::fs::PermissionsExt;
    let index = AttrMoves {
        index: Some(false),
        ..Default::default()
    };
    let lock = AttrMoves {
        read_only: Some(true),
        ..Default::default()
    };
    for (moves, hidden) in [(&index, None), (&lock, None), (&index, Some(true))] {
        let t = tempfile::tempdir().unwrap();
        let (tree, outside) = (t.path().join("tree"), t.path().join("outside"));
        for dir in [&tree.join("sub"), &outside] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("in.txt"), "x").unwrap();
        }
        std::fs::write(tree.join("a.txt"), "x").unwrap();
        if !crate::meta::supported(&outside) {
            eprintln!("no user attributes in the temp folder");
            return;
        }
        let (at, aside, to) = (tree.join("sub"), t.path().join("aside"), outside.clone());
        BEFORE_ENTRY.set(Some(Box::new(move |name: &std::ffi::CStr| {
            if name == c"sub" && !aside.exists() {
                // Read-only has shut the folder by now.
                std::fs::set_permissions(at.parent().unwrap(), PermissionsExt::from_mode(0o755))
                    .unwrap();
                std::fs::rename(&at, &aside).unwrap();
                std::os::unix::fs::symlink(&to, &at).unwrap();
            }
        })));
        let written = write_item(&tree, moves, hidden, true);
        BEFORE_ENTRY.take();
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o200;
        let went = match moves.read_only {
            Some(_) => mode(&tree.join("a.txt")) == 0,
            None => crate::meta::robots(&tree.join("a.txt"), crate::meta::INDEX) == Some(false),
        };
        set_read_only_tree(&tree, false).unwrap();
        written.unwrap();
        assert!(went, "the rest of the folder is written");
        for theirs in [&outside, &outside.join("in.txt")] {
            let index = crate::meta::robots(theirs, crate::meta::INDEX);
            assert_eq!((mode(theirs), index), (0o200, Some(true)), "{theirs:?}");
        }
        assert!(!outside.join(".hidden").exists());
    }
}

#[test]
fn read_only_and_hidden_land_together_down_a_tree() {
    let base = tempfile::tempdir().unwrap();
    let tree = base.path().join("tree");
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    std::fs::write(tree.join("sub").join("a.txt"), "x").unwrap();
    let list = |d: &Path| std::fs::read_to_string(d.join(".hidden")).ok();
    let lock = AttrMoves {
        read_only: Some(true),
        ..Default::default()
    };
    let written = write_item(&tree, &lock, Some(true), true);
    let listed = (list(&tree), list(&tree.join("sub")));
    let locked = std::fs::metadata(&tree).unwrap().permissions().readonly();
    let again = write_item(&tree, &AttrMoves::default(), Some(false), true);
    set_read_only_tree(&tree, false).unwrap();
    written.unwrap();
    assert_eq!(listed.0.as_deref(), Some("sub\n"));
    assert_eq!(listed.1.as_deref(), Some("a.txt\n"));
    assert!(locked, "the folder is read-only after");
    assert!(again.is_err(), "a read-only folder's list is not written");
}

#[test]
fn the_read_only_tree_leaves_symlinked_files_and_folders_alone() {
    use std::os::unix::fs::PermissionsExt;
    let base = tempfile::tempdir().unwrap();
    let tree = base.path().join("tree");
    let outside = base.path().join("outside");
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(tree.join("sub").join("a.txt"), "x").unwrap();
    std::fs::write(outside.join("b.txt"), "x").unwrap();
    std::os::unix::fs::symlink(outside.join("b.txt"), tree.join("b-link")).unwrap();
    std::os::unix::fs::symlink(&outside, tree.join("sub").join("outside-link")).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    for p in [&tree, &tree.join("sub"), &outside] {
        std::fs::set_permissions(p, PermissionsExt::from_mode(0o755)).unwrap();
    }
    for p in [tree.join("sub").join("a.txt"), outside.join("b.txt")] {
        std::fs::set_permissions(&p, PermissionsExt::from_mode(0o644)).unwrap();
    }
    set_read_only_tree(&tree, true).unwrap();
    assert_eq!(mode(&tree), 0o555);
    assert_eq!(mode(&tree.join("sub")), 0o555);
    assert_eq!(mode(&tree.join("sub").join("a.txt")), 0o444);
    assert_eq!(mode(&outside), 0o755, "a linked folder keeps its mode");
    assert_eq!(
        mode(&outside.join("b.txt")),
        0o644,
        "a linked file keeps its mode"
    );
    set_read_only_tree(&tree, false).unwrap();
    assert_eq!(mode(&tree.join("sub")), 0o755);
    assert_eq!(mode(&tree.join("sub").join("a.txt")), 0o644);
}

#[test]
fn apply_to_subfolders_skips_a_folder_link() {
    use std::os::unix::fs::PermissionsExt;
    let base = tempfile::tempdir().unwrap();
    let real = base.path().join("real");
    let outside = base.path().join("outside");
    let link = base.path().join("link");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::create_dir_all(outside.join("sub")).unwrap();
    std::fs::write(real.join("a.txt"), "x").unwrap();
    std::fs::write(outside.join("b.txt"), "x").unwrap();
    std::fs::set_permissions(outside.join("b.txt"), PermissionsExt::from_mode(0o644)).unwrap();
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let lock = AttrMoves {
        read_only: Some(true),
        ..Default::default()
    };
    let w = write_set(vec![real, link], lock, Some(true), true);
    let (inside, linked) = (mode(&w.now[0].join("a.txt")), mode(&outside.join("b.txt")));
    let listed = std::fs::read_to_string(outside.join(".hidden")).ok();
    for p in w.now.iter().chain([&outside]) {
        let _ = set_read_only_tree(p, false);
    }
    assert_eq!(inside, 0o444, "the real folder's file is read-only");
    assert_eq!(linked, 0o644, "the linked folder's file keeps its mode");
    assert_eq!(listed, None, "the linked folder gets no .hidden");
}

#[test]
fn a_folder_link_is_no_real_dir_and_its_tree_is_not_entered() {
    use std::os::unix::fs::PermissionsExt;
    let base = tempfile::tempdir().unwrap();
    let outside = base.path().join("outside");
    let link = base.path().join("link");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("b.txt"), "x").unwrap();
    std::fs::set_permissions(outside.join("b.txt"), PermissionsExt::from_mode(0o644)).unwrap();
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    assert!(is_real_dir(&outside));
    assert!(!is_real_dir(&link), "a folder link is no real folder");
    assert!(!is_real_dir(&outside.join("b.txt")));

    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    set_read_only_tree(&link, true).unwrap();
    let linked = mode(&outside.join("b.txt"));
    set_hidden_tree(&link, true).unwrap();
    set_read_only(&outside, false).unwrap();
    assert_eq!(linked, 0o644, "the tree write stops at the link");
    assert!(
        !outside.join(".hidden").exists(),
        "the linked folder gets no .hidden"
    );
}

#[test]
fn a_walk_past_the_limit_is_partial() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..=WALK_LIMIT {
        std::fs::File::create(dir.path().join(i.to_string())).unwrap();
    }
    let t = folder_totals(dir.path());
    assert!(t.partial, "a walk cut at the limit is partial");
    let small = tempfile::tempdir().unwrap();
    std::fs::write(small.path().join("a"), "x").unwrap();
    assert!(
        !folder_totals(small.path()).partial,
        "a whole walk is exact"
    );
}

/// Whether `text` names `day` where the long date puts the weekday: first when it leads. Where
/// the UI does not speak the LC_TIME locale's language, whether it leaves `day` out.
fn names_day(text: &str, day: &str) -> bool {
    if !crate::i18n::STRINGS.words_in("date-today", &crate::locale::time_locale()) {
        return !text.contains(day);
    }
    if crate::locale::long_date_format().starts_with("%A") {
        text.starts_with(day)
    } else {
        text.contains(day)
    }
}

#[test]
fn times_name_today_and_carry_seconds() {
    let now = now_secs();
    let today = format_time(now, crate::locale::is_12h());
    assert!(names_day(&today, "Today"), "{today}");
    assert_eq!(today.matches(':').count(), 2, "{today}");
    if crate::locale::long_date_format().contains("%B") {
        let month = crate::locale::strftime(&crate::locale::localtime(now), c"%B");
        assert!(today.contains(&month), "{today} names {month}");
    }
    let then = now - 10 * 86_400;
    let old = format_time(then, crate::locale::is_12h());
    let long = crate::locale::long_date(&crate::locale::localtime(then));
    assert!(
        old.starts_with(&format!("{long}, ")),
        "{old} is the locale's {long}"
    );
}

/// Among another language's month names the weekday stays.
#[test]
fn today_stands_for_the_weekday_only_in_the_dates_own_language() {
    let now = now_secs();
    let long = crate::locale::long_date(&crate::locale::localtime(now));
    let english = long_date_in(now, now, false, true, "C.UTF-8");
    assert!(english.contains("Today"), "{english}");
    let other = long_date_in(now, now, false, true, "hu_HU.UTF-8");
    assert!(!other.contains("Today"), "{other}");
    assert!(other.starts_with(&format!("{long}, ")), "{other} is {long}");
}

#[test]
fn the_day_distance_counts_across_months_and_years() {
    let day = |y: i32, m: i32, d: i32| {
        civil_day(&libc::tm {
            tm_sec: 0,
            tm_min: 0,
            tm_hour: 12,
            tm_mday: d,
            tm_mon: m - 1,
            tm_year: y - 1900,
            tm_wday: 0,
            tm_yday: 0,
            tm_isdst: 0,
            tm_gmtoff: 0,
            tm_zone: std::ptr::null(),
        })
    };
    assert_eq!(day(2027, 1, 1) - day(2026, 12, 31), 1, "new year");
    assert_eq!(day(2026, 10, 1) - day(2026, 9, 30), 1, "new month");
    assert_eq!(day(2024, 3, 1) - day(2024, 2, 29), 1, "leap day");
    assert_eq!(day(2026, 1, 1) - day(2025, 1, 1), 365);
    assert_eq!(day(1970, 1, 1), 0, "the epoch");
}

#[test]
fn the_task_panes_date_names_yesterday_and_drops_the_seconds() {
    let now = now_secs();
    let is_12h = crate::locale::is_12h();
    let today = format_pane_time(now, is_12h);
    assert!(names_day(&today, "Today"), "{today}");
    assert_eq!(today.matches(':').count(), 1, "{today}");
    let old = format_pane_time(now - 10 * 86_400, is_12h);
    assert!(
        !old.contains("Today") && !old.contains("Yesterday"),
        "{old}"
    );
    // A day back is the day before, except within an hour of
    // midnight, where a DST shift can leave it on the same date.
    let hour = crate::locale::localtime(now).tm_hour;
    if (1..23).contains(&hour) {
        let yesterday = format_pane_time(now - 86_400, is_12h);
        assert!(names_day(&yesterday, "Yesterday"), "{yesterday}");
    }
}

#[test]
fn applying_to_subfolders_leaves_a_drive_mounted_inside_alone() {
    use std::os::unix::fs::PermissionsExt;
    const INSIDE: &str = "REPRISE_PROPS_MOUNT_TEST";
    if std::env::var_os(INSIDE).is_none() {
        crate::testfs::in_own_namespace(
            "props::tests::applying_to_subfolders_leaves_a_drive_mounted_inside_alone",
            INSIDE,
        );
        return;
    }
    let t = tempfile::tempdir().unwrap();
    let top = t.path().join("top");
    let (sub, mnt) = (top.join("sub"), top.join("sub/drive"));
    std::fs::create_dir_all(&mnt).unwrap();
    std::fs::write(sub.join("mine"), "").unwrap();
    let c = |p: &Path| std::ffi::CString::new(p.as_os_str().as_encoded_bytes()).unwrap();
    // SAFETY: NUL-terminated strings that outlive the call; the mount is this namespace's own.
    let mounted = unsafe {
        libc::mount(
            c"tmpfs".as_ptr(),
            c(&mnt).as_ptr(),
            c"tmpfs".as_ptr(),
            0,
            std::ptr::null(),
        )
    };
    assert_eq!(mounted, 0, "{}", std::io::Error::last_os_error());
    std::fs::create_dir(mnt.join("folder")).unwrap();
    std::fs::write(mnt.join("theirs"), "").unwrap();
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let drive_modes = [mode(&mnt), mode(&mnt.join("theirs"))];

    set_read_only_tree(&top, true).unwrap();
    assert_eq!(mode(&sub.join("mine")) & 0o222, 0, "the folder's own file");
    assert_eq!([mode(&mnt), mode(&mnt.join("theirs"))], drive_modes);
    set_read_only_tree(&top, false).unwrap();

    set_hidden_tree(&top, true).unwrap();
    assert!(sub.join(".hidden").exists());
    assert!(
        !mnt.join(".hidden").exists(),
        "no list written on the drive"
    );

    let index = AttrMoves {
        index: Some(false),
        ..Default::default()
    };
    write_attrs(&top, &index, true).unwrap();
    assert_eq!(
        crate::meta::robots(&sub.join("mine"), crate::meta::INDEX),
        Some(false)
    );
    for p in [&mnt, &mnt.join("folder"), &mnt.join("theirs")] {
        assert_ne!(
            crate::meta::robots(p, crate::meta::INDEX),
            Some(false),
            "{}",
            p.display()
        );
    }
    // SAFETY: a NUL-terminated path that outlives the call.
    unsafe { libc::umount2(c(&mnt).as_ptr(), 0) };
}

#[test]
fn a_default_set_while_another_writer_edits_mimeapps_list_keeps_both() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("mimeapps.list");
    let slow = {
        let path = path.clone();
        std::thread::spawn(move || {
            crate::ops::locked_edit::<()>(&path, false, |text| {
                std::thread::sleep(std::time::Duration::from_millis(300));
                Ok(with_default(text, "text/plain", "zed.desktop"))
            })
            .unwrap()
            .unwrap()
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(100));
    let edit = [("image/png".to_string(), Some("viewer.desktop".to_string()))];
    edit_defaults_in(&path, &edit).unwrap();
    slow.join().unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        default_in_list(&text, "text/plain").as_deref(),
        Some("zed.desktop")
    );
    assert_eq!(
        default_in_list(&text, "image/png").as_deref(),
        Some("viewer.desktop")
    );
}

#[test]
fn edit_opens_a_picture_or_photo_in_paint_whose_entry_lists_it_and_text_in_the_text_editor() {
    let editor = |name: &str, mime: &str| super::editor(Path::new(name), Some(mime));
    let entry = include_str!("../../../../data/apps/reprise-paint.desktop");
    let types = entry.lines().find_map(|l| l.strip_prefix("MimeType="));
    for (name, mime) in [
        ("/d/cat.PNG", "image/png"),
        ("/d/cat.jpeg", "image/jpeg"),
        ("/d/cat.jxl", "image/jxl"),
        ("/d/cat.HEIC", "image/heic"),
        ("/d/cat.heif", "image/heif"),
        ("/d/cat.tif", "image/tiff"),
    ] {
        assert_eq!(editor(name, mime), Some(Editor::Paint), "{name}");
        let listed = types.is_some_and(|t| t.split(';').any(|t| t == mime));
        assert!(listed, "Open With offers Paint for {mime}");
    }
    assert_eq!(editor("/d/cat.gif", "image/gif"), None);
    assert_eq!(editor("/d/notes.txt", "text/plain"), Some(Editor::Text));
    assert_eq!(editor("/d/a.pdf", "application/pdf"), None);
}

#[test]
fn open_runs_the_default_program_else_shows_the_file_in_its_folder() {
    let path = Path::new("/home/u/Downloads/a.qqz");
    let program = Opening {
        argv: vec!["viewer".into(), path.into()],
        app: Some("viewer.desktop".parse().unwrap()),
        dir: Some("/opt/viewer".into()),
    };
    assert_eq!(open_command(path, Ok(Some(program.clone()))), program);
    let shown = Opening {
        argv: vec!["reprise-explorer".into(), "--select".into(), path.into()],
        app: None,
        dir: None,
    };
    assert_eq!(
        open_command(path, Ok(None)),
        shown,
        "no program for the type"
    );
    let refused = apps::ExecRefused {
        name: "viewer".into(),
        why: Box::new(apps::Refusal::Quoted),
    };
    assert_eq!(open_command(path, Err(refused)), shown, "a refused Exec=");
}

#[test]
fn a_twin_standing_in_for_a_parent_types_default_is_one_the_parent_keeps() {
    let tree = MimeTree::parse([""], ["text/x-csrc text/plain\n"]);
    let mut apps: Vec<AppEntry> = [
        "editor.desktop",
        "editor_editor.desktop",
        "org.x.Editor.desktop",
    ]
    .iter()
    .map(|id| AppEntry {
        name: "Editor".into(),
        ..app(id, &["text/plain"])
    })
    .collect();
    apps[0].shown = false;
    let lists = [MimeList::parse(
        "[Default Applications]\ntext/plain=editor.desktop\n\
         [Removed Associations]\ntext/plain=editor_editor.desktop;\n",
    )];
    let at = default_type_in_lists(&lists, &tree, "text/x-csrc", &apps);
    assert_eq!(at, "text/plain");
    assert_eq!(
        default_type_in_lists(&lists, &tree, "image/png", &apps),
        "image/png",
        "a type with no default is its own"
    );
    let removed = |id: &apps::DesktopId| removed_in_lists(&lists, &tree, &at, id);
    assert_eq!(apps::listed_as(&apps, &[1, 2], 0, &removed), 2);
}

#[test]
fn a_hidden_item_of_the_home_folder_among_others_gets_no_new_rights() {
    use crate::rights::{Access, Change, Kept};
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let paths = [".netrc", ".ssh", "Music", "song"].map(|n| t.path().join(n));
    let [netrc, ssh, music, song] = &paths;
    for dir in [ssh, music] {
        std::fs::create_dir(dir).unwrap();
    }
    for file in [netrc, song] {
        std::fs::write(file, "x").unwrap();
    }
    let chmod = |p: &Path| std::fs::set_permissions(p, PermissionsExt::from_mode(0o700)).unwrap();
    paths.iter().for_each(|p| chmod(p));
    let modes = || {
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        paths.each_ref().map(|p| mode(p))
    };
    let read = paths.each_ref().map(|p| Rights::read(p));
    let rights = Rights::shared(read.iter().map(Option::as_ref)).unwrap();
    let change = Change {
        group: None,
        others: Some(Access::Open),
    };
    let picked = |inside| rights.choices().map(|c| c.picked(change, inside));
    let moves = |inside| AttrMoves {
        allow: picked(inside).map(|p| p.at_home(t.path())),
        ..Default::default()
    };
    let hidden: [(PathBuf, Kept); 2] =
        [netrc, ssh].map(|p| (p.file_name().unwrap().into(), Kept::Hidden));
    let w = write_set(paths.to_vec(), moves(true), None, false);
    assert_eq!(w.kept, hidden);
    assert!(w.failed.is_empty(), "{w:?}");
    assert_eq!(
        w.whole,
        std::slice::from_ref(music),
        "with everything inside, later"
    );
    assert_eq!(modes(), [0o700, 0o700, 0o700, 0o705]);
    let w = write_set(paths.to_vec(), moves(false), None, false);
    assert_eq!((w.kept, w.whole), (hidden.into(), vec![]));
    assert_eq!(modes(), [0o700, 0o700, 0o705, 0o705]);
    let w = write_set(vec![netrc.clone()], moves(false), None, false);
    assert_eq!(w.kept, []);
    assert_eq!(modes(), [0o705, 0o700, 0o705, 0o705], "chosen by itself");
}

#[test]
fn an_item_left_alone_among_others_stays_read_only_with_its_note() {
    use crate::rights::{Access, Change, Kept};
    use std::os::unix::fs::{PermissionsExt, symlink};
    let t = tempfile::tempdir().unwrap();
    let paths = [".netrc", "keys", "song"].map(|n| t.path().join(n));
    let mode = |p: &PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    for path in &paths {
        std::fs::write(path, "x").unwrap();
        std::fs::set_permissions(path, PermissionsExt::from_mode(0o660)).unwrap();
        set_read_only(path, true).unwrap();
    }
    symlink("keys", t.path().join(".keys")).unwrap();
    let note = || paths.each_ref().map(|p| crate::readonly::gives_back(p));
    let noted = note();
    let read = paths.each_ref().map(|p| Rights::read(p));
    let rights = Rights::shared(read.iter().map(Option::as_ref)).unwrap();
    let change = Change {
        group: None,
        others: Some(Access::Change),
    };
    let picked = rights.choices().unwrap().picked(change, false);
    let moves = AttrMoves {
        read_only: Some(false),
        allow: Some(picked.at_home(t.path())),
        ..Default::default()
    };
    let w = write_set(paths.to_vec(), moves, None, false);
    let kept = [(".netrc", Kept::Hidden), ("keys", Kept::LinkedAtHome)];
    assert_eq!(w.kept, kept.map(|(name, why)| (name.into(), why)));
    assert_eq!(paths.each_ref().map(mode)[..2], [0o440; 2]);
    assert_eq!(note()[..2], noted[..2]);
    assert_eq!(mode(&paths[2]) & 0o606, 0o606);
}
