use super::*;
use crate::program::unheld;

fn no_removals(_: &DesktopId) -> bool {
    false
}

const FIREFOX: &str =
    "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\nIcon=firefox\n";

#[test]
fn a_link_file_round_trips_and_keeps_its_keys_to_itself() {
    let text = link_text("Example\nExec=x", "https://example.org/a%20b").unwrap();
    assert_eq!(
        text,
        "[Desktop Entry]\nType=Link\nName=ExampleExec=x\nIcon=text-html\n\
         URL=https://example.org/a%20b\n"
    );
    assert_eq!(
        parse_link(&text),
        Some(LinkEntry {
            name: "ExampleExec=x".into(),
            url: "https://example.org/a%20b".into(),
            icon: Some("text-html".into()),
        })
    );
    assert_eq!(link_text("x", "https://a.test/\nExec=y"), None);
    assert_eq!(parse_link(FIREFOX), None);
    assert_eq!(parse_link("[Desktop Entry]\nType=Link\nName=x\n"), None);
    assert_eq!(
        parse_link("[Desktop Entry]\nType=Link\nName=x\nURL=file:///bin/sh\n"),
        None
    );
}

#[test]
fn parses_application_and_strips_codes() {
    let e = parse_desktop(FIREFOX, &"firefox.desktop".parse().unwrap()).unwrap();
    assert_eq!(e.name, "Firefox");
    assert_eq!(launch_argv(&e, "foot").unwrap(), ["firefox"]);
    assert!(!e.terminal);
    assert_eq!(
        strip_field_codes("app %F --flag %c \"%k\" %%"),
        "app --flag \"\" %"
    );
    assert_eq!(
        strip_field_codes("app   \"two  spaces\"  x"),
        "app \"two  spaces\" x",
        "whitespace inside quotes is the argument's"
    );
}

#[test]
fn an_entry_wears_its_reprise_icon_ahead_of_its_icon() {
    let icon = |keys: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName=G\nExec=g\n{keys}");
        parse_desktop(&text, &"g.desktop".parse().unwrap())
            .unwrap()
            .icon
    };
    let both = "Icon=applications-graphics\nX-Reprise-Icon=reprise-paint\n";
    assert_eq!(icon(both).as_deref(), Some("reprise-paint"));
    let empty = "Icon=applications-graphics\nX-Reprise-Icon=\n";
    assert_eq!(icon(empty).as_deref(), Some("applications-graphics"));
    assert_eq!(icon("").as_deref(), None);
}

#[test]
fn path_is_the_folder_an_entry_starts_in() {
    let entry = |path: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName=G\nExec=g\n{path}");
        parse_desktop(&text, &"g.desktop".parse().unwrap())
            .unwrap()
            .path
    };
    assert_eq!(entry("Path=/opt/game\n"), Some("/opt/game".into()));
    assert_eq!(entry("Path=\n"), None);
    assert_eq!(entry(""), None);
}

#[test]
fn exec_argv_follows_the_spec_not_the_shell() {
    assert_eq!(exec_argv("app -a %f --b"), vec!["app", "-a", "--b"]);
    assert_eq!(
        exec_argv("\"/opt/my app/bin\" \"a \\\"quoted\\\" $HOME\" `x`;y 100%%"),
        vec!["/opt/my app/bin", "a \"quoted\" $HOME", "`x`;y", "100%"]
    );
    assert_eq!(exec_argv("  spaced   out  "), vec!["spaced", "out"]);
    assert_eq!(
        exec_argv("\"\""),
        vec![""],
        "an empty quoted argument stays"
    );
    assert!(exec_argv("").is_empty());
}

/// The entries Wine writes for an installed program escape its path outside quotes.
#[test]
fn a_backslash_outside_quotes_takes_the_next_character_as_it_is() {
    let text = r#"[Desktop Entry]
Type=Application
Name=7-Zip
Exec=env WINEPREFIX="/home/u/.wine" wine-stable C:\\\\ProgramData\\\\Start\\ Menu\\\\7-Zip\\ File\\ Manager.lnk %f
"#;
    let app = parse_desktop(text, &"7zip.desktop".parse().unwrap()).unwrap();
    let words = [
        "env",
        "WINEPREFIX=/home/u/.wine",
        "wine-stable",
        r"C:\ProgramData\Start Menu\7-Zip File Manager.lnk",
    ];
    assert_eq!(launch_argv(&app, "foot").unwrap(), words);
    assert_eq!(exec_argv(&app.exec_line), words);
    assert_eq!(exec_argv(&strip_field_codes(&app.exec_line)), words);
    let copy = app_launcher_text("7-Zip", &app).unwrap();
    let copy = parse_desktop(&copy, &"copy.desktop".parse().unwrap()).unwrap();
    assert_eq!(exec_argv(&copy.exec_line), words, "a launcher made from it");

    for (exec, words) in [
        (r#"a\"b c\" d"#, &["a\"b", "c\"", "d"][..]),
        (r#""a\b" "c\\" \\ \'"#, &["a\\b", "c\\", "\\", "'"]),
        (r"a \ b\", &["a", " b\\"]),
    ] {
        assert_eq!(exec_argv(exec), words, "{exec}");
    }
    assert_eq!(
        exec_program_and_rest(r"/opt/My\ App/run --go"),
        ("/opt/My App/run".to_string(), "--go")
    );
}

/// Every check of an entry reads the words its start runs.
#[test]
fn an_escaped_field_code_or_quote_hides_nothing_from_a_check() {
    let argv = |exec: &str| split_exec(exec, |code| vec![format!("<{code}>").into()]);
    assert_eq!(argv(r"a\%f 100\%%"), ["a<f>", "100%"]);
    assert_eq!(file_code(r"a \%f"), Some('f'));
    assert!(codes_its_program(r"\%f x"));
    assert!(!codes_its_program(r"a\ b %f"));
    assert_eq!(strip_field_codes(r"a\%f 100\%% b%"), "a 100% b");
    // The escaped quote opens nothing, so the next one does and the code stands inside it.
    assert!(quotes_a_field_code(r#"sh -c \""%f""#));
    assert!(!quotes_a_field_code(r#"sh -c \"%f\""#));
}

#[test]
fn a_quoted_program_splits_off_its_arguments_and_round_trips_through_in_terminal() {
    assert_eq!(
        exec_program_and_rest("  \"/opt/My Term/term\"  --hold -o \"a b\" "),
        ("/opt/My Term/term".to_string(), "--hold -o \"a b\"")
    );
    assert_eq!(exec_program_and_rest("foot"), ("foot".to_string(), ""));
    assert_eq!(exec_program_and_rest(""), (String::new(), ""));
    for program in ["foot", "/home/u/My Apps/x.AppImage", "a\"b`c$d\\e%f", ""] {
        let terminal = format!("{} --hold", exec_quote(program));
        assert_eq!(exec_program_and_rest(&terminal).0, program, "{terminal}");
        assert_eq!(
            in_terminal(&terminal, vec!["top".into()]).unwrap(),
            [program, "--hold", "-e", "top"].map(OsString::from),
            "{terminal}"
        );
    }
    assert_eq!(exec_quote("foot"), "foot", "a plain program stays bare");
}

#[test]
fn string_values_decode_the_spec_escapes() {
    let kv = desktop_entry_kv("[Desktop Entry]\nName=a\\sb\\tc\\\\d\\;e\\\n");
    assert_eq!(
        kv["Name"], "a b\tc\\d\\;e\\",
        "a pair it does not know stays"
    );
    for v in ["plain", "back\\slash", "line\nbreak", "tab\tcr\r", "\\s"] {
        let text = format!("[Desktop Entry]\nName={}\n", escape_value(v));
        assert_eq!(desktop_entry_kv(&text)["Name"], v, "{text}");
    }
}

#[test]
fn a_launcher_to_a_program_keeps_its_file_code_and_drops_the_others() {
    let id: DesktopId = "paint.desktop".parse().unwrap();
    for (exec, want) in [
        ("reprise-paint %f", "reprise-paint %f"),
        ("firefox --new-window %u", "firefox --new-window %u"),
        (
            "\"my app\" -p 50%% %k --icon %i %F",
            "\"my app\" -p 50%% --icon %F",
        ),
        ("reprise-notepad", "reprise-notepad"),
        ("app --open=%u", "app --open=%u"),
        ("app --open=%u%% %k", "app --open=%u%%"),
    ] {
        let app = parse_desktop(
            &format!("[Desktop Entry]\nType=Application\nName=P\nExec={exec}\n"),
            &id,
        )
        .unwrap();
        let text = app_launcher_text("P", &app).unwrap();
        let written = parse_desktop(&text, &id).unwrap();
        assert_eq!(written.exec_line, want, "{exec}");
        assert_eq!(written.takes_files(), app.takes_files(), "{exec}");
    }
}

#[test]
fn a_hostile_label_stays_on_its_line_and_a_hostile_command_is_refused() {
    let text = launcher_text(
        "Shortcut to a\nExec=evil",
        Some("i\rcon"),
        Launch::Exec("xdg-open x"),
    )
    .unwrap();
    assert_eq!(
        text,
        "[Desktop Entry]\nType=Application\nName=Shortcut to aExec=evil\n\
         Icon=icon\nExec=xdg-open x\n"
    );
    let path = Path::new("/home/u/a\nExec=evil");
    assert_eq!(
        launcher_text("x", None, Launch::Exec(&open_command_for(path).unwrap())),
        None,
        "a command with a line break has no value that keeps it"
    );
    assert_eq!(
        launcher_text("x", None, Launch::Action("show\ndesktop")).unwrap(),
        "[Desktop Entry]\nType=Application\nName=x\nX-Reprise-Action=showdesktop\n"
    );
}

#[test]
fn a_new_name_replaces_every_name_of_the_entry_and_nothing_else() {
    let text = "# keep\r\n[Desktop Entry]\r\nType=Application\r\nName[de]=Feuerfuchs\r\n\
                Name = Firefox\r\nGenericName=Browser\r\nName=Second\r\nExec=firefox\r\n\
                [Desktop Action new]\r\nName=New Window\r\nExec=firefox -n\r\n";
    assert_eq!(
        with_name(text, "Web\nExec=evil \\ s"),
        "# keep\r\n[Desktop Entry]\r\nType=Application\r\n\
         Name=WebExec=evil \\\\ s\r\nGenericName=Browser\r\nExec=firefox\r\n\
         [Desktop Action new]\r\nName=New Window\r\nExec=firefox -n\r\n"
    );
    assert_eq!(
        desktop_entry_kv(&with_name(FIREFOX, "a\\b"))["Name"],
        "a\\b",
        "the value reads back as typed"
    );
}

#[test]
fn a_written_launcher_is_executable_and_trusted_and_a_plain_file_is_not() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("app.desktop");
    write_launcher(&path, FIREFOX).unwrap();
    assert!(is_trusted(&path));
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_ne!(mode & 0o111, 0, "executable");
    let plain = t.path().join("plain.desktop");
    std::fs::write(&plain, FIREFOX).unwrap();
    assert!(!is_trusted(&plain));
    assert!(!is_trusted(&t.path().join("missing.desktop")));
}

#[test]
fn renaming_a_launcher_rewrites_it_in_place_and_keeps_its_mode_and_trust() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("firefox.desktop");
    std::fs::write(&path, FIREFOX).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
    set_trusted(&path).unwrap();
    set_launcher_name(&path, "Web").unwrap();
    assert!(is_trusted(&path), "the rewrite keeps the trust marker");
    let names: Vec<_> = std::fs::read_dir(t.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["firefox.desktop"], "no temp file is left behind");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        FIREFOX.replace("Name=Firefox", "Name=Web")
    );
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o7777, 0o750);
    assert_eq!(
        set_launcher_name(&path, "\n").unwrap_err().kind(),
        std::io::ErrorKind::InvalidInput,
        "a name of control characters only is refused"
    );
}

#[test]
fn a_shortcut_opens_the_path_it_was_made_for() {
    assert_eq!(
        launcher_text(
            "Shortcut to notes.txt",
            Some("text-plain"),
            Launch::Exec(&open_command_for(Path::new("/home/u/notes.txt")).unwrap())
        )
        .unwrap(),
        "[Desktop Entry]\nType=Application\nName=Shortcut to notes.txt\n\
         Icon=text-plain\nExec=xdg-open /home/u/notes.txt\n"
    );
    for p in [
        "/home/u/my  notes.txt",
        "/home/u/it's",
        "/home/u/$HOME `id` \"q\"",
        "/home/u/back\\slash\\\"",
        "/home/u/50% off %f",
        "/home/u/x[1]*?.txt",
        "/home/u/a;b&c|d>e",
    ] {
        let cmd = open_command_for(Path::new(p)).unwrap();
        let text = launcher_text("s", None, Launch::Exec(&cmd)).unwrap();
        let entry = parse_desktop(&text, &"s.desktop".parse().unwrap()).unwrap();
        assert_eq!(
            launch_argv(&entry, "foot").unwrap(),
            ["xdg-open", p],
            "{text}"
        );
    }
}

#[test]
fn a_shortcut_to_a_name_that_is_not_utf8_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(b"/home/u/a\xffb.txt"));
    assert_eq!(open_command_for(path), None);
}

#[test]
fn open_argv_for_keeps_a_name_that_is_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(b"/nonexistent/a\xffb.txt"));
    assert_eq!(
        open_argv_for(path),
        [OsString::from("xdg-open"), path.as_os_str().to_owned()]
    );
    let dir = std::env::temp_dir();
    assert_eq!(
        open_argv_for(&dir)[0],
        "reprise-explorer",
        "a folder opens in Explorer"
    );
}

#[test]
fn excludes_hidden_nodisplay_wrong_type_and_showin() {
    assert!(
        parse_desktop(
            "[Desktop Entry]\nType=Link\nName=x\nExec=x\n",
            &"a.desktop".parse().unwrap()
        )
        .is_none()
    );
    let quiet = "[Desktop Entry]\nType=Application\nName=x\nExec=x\nNoDisplay=true\n";
    assert!(parse_desktop(quiet, &"a.desktop".parse().unwrap()).is_none());
    assert!(
        !parse_desktop_any(quiet, &"a.desktop".parse().unwrap())
            .unwrap()
            .shown,
        "the index keeps it, unshown"
    );
    assert!(
        parse_desktop(
            "[Desktop Entry]\nType=Application\nName=x\nExec=x\n",
            &"a.desktop".parse().unwrap()
        )
        .unwrap()
        .shown
    );
    assert!(
        parse_desktop(
            "[Desktop Entry]\nType=Application\nName=x\nExec=x\nHidden=true\n",
            &"a.desktop".parse().unwrap()
        )
        .is_none()
    );
    assert!(
        parse_desktop(
            "[Desktop Entry]\nType=Application\nName=x\n",
            &"a.desktop".parse().unwrap()
        )
        .is_none()
    );
    assert!(
        parse_desktop(
            "[Other]\nType=Application\nName=x\nExec=x\n",
            &"a.desktop".parse().unwrap()
        )
        .is_none()
    );
}

#[test]
fn default_terminal_is_reprise() {
    let argv = in_terminal(DEFAULT_TERMINAL, vec!["top".into()]).unwrap();
    assert_eq!(argv, ["reprise-terminal", "-e", "top"]);
}

#[test]
fn the_terminal_runs_alone_in_the_scope_of_the_entry_naming_its_program() {
    let foot = parse_desktop(
        "[Desktop Entry]\nType=Application\nName=Foot\nExec=foot\n",
        &"org.codeberg.dnkl.foot.desktop".parse().unwrap(),
    )
    .map(|e| AppEntry {
        startup_wm_class: Some("foot".into()),
        ..e
    })
    .unwrap();
    let apps = [foot];
    assert_eq!(
        terminal_argv("\"/usr/bin/foot\" --hold"),
        ["/usr/bin/foot", "--hold"]
    );
    assert_eq!(
        terminal_app("/usr/bin/foot --hold", &apps)
            .map(|a| a.to_string())
            .as_deref(),
        Some("org.codeberg.dnkl.foot")
    );
    assert_eq!(
        terminal_app(DEFAULT_TERMINAL, &apps)
            .map(|a| a.to_string())
            .as_deref(),
        Some("reprise-terminal"),
        "no entry: the program's name"
    );
    assert_eq!(terminal_app("", &apps), None);
}

#[test]
fn terminal_entries_wrap_in_terminal() {
    let e = parse_desktop(
        "[Desktop Entry]\nType=Application\nName=htop\nExec=htop\nTerminal=true\n",
        &"htop.desktop".parse().unwrap(),
    )
    .unwrap();
    assert!(e.terminal);
    let argv = launch_argv(&e, "alacritty").unwrap();
    assert_eq!(argv[2..4], ["/bin/sh", "-c"], "it waits after a short run");
    assert_eq!(argv[5], "htop", "the title");
    assert_eq!(unheld(argv), ["alacritty", "-e", "htop"]);
    assert_eq!(
        open_args_argv(&e, "alacritty", Vec::new()).unwrap(),
        ["alacritty", "-e", "htop"],
        "a program that opens files closes with its window"
    );
}

#[test]
fn a_menu_entry_whose_lone_program_holds_equals_is_refused_under_xterm() {
    let e = parse_desktop(
        "[Desktop Entry]\nType=Application\nName=Tool\nExec=/opt/a=b/tool\nTerminal=true\n",
        &"tool.desktop".parse().unwrap(),
    )
    .unwrap();
    let refused = launch_argv(&e, "xterm").unwrap_err();
    assert_eq!(
        (refused.name.as_str(), *refused.why),
        ("Tool", Refusal::Equals)
    );
    assert_eq!(
        unheld(launch_argv(&e, "foot").unwrap()),
        ["foot", "-e", "/opt/a=b/tool"],
        "foot runs it with no hop"
    );
}

#[test]
fn launch_argv_passes_shell_syntax_through_as_plain_arguments() {
    let e = parse_desktop(
        "[Desktop Entry]\nType=Application\nName=x\n\
         Exec=prog $HOME `id`; *.txt \"a b\" %U\n",
        &"x.desktop".parse().unwrap(),
    )
    .unwrap();
    assert_eq!(
        launch_argv(&e, "foot").unwrap(),
        ["prog", "$HOME", "`id`;", "*.txt", "a b"]
    );
}

#[test]
fn an_entry_without_a_file_code_opens_with_no_file() {
    let e = parse_desktop(
        "[Desktop Entry]\nType=Application\nName=Term\nExec=gnome-terminal --daemon\n",
        &"t.desktop".parse().unwrap(),
    )
    .unwrap();
    assert_eq!(
        open_argv(&e, "foot", Path::new("/home/u/-rf")).unwrap(),
        ["gnome-terminal", "--daemon"]
    );
}

#[test]
fn icon_and_name_codes_expand_from_the_entry() {
    let e = parse_desktop(
        "[Desktop Entry]\nType=Application\nName=My Ed\nIcon=ed\n\
         Exec=ed %i --title %c --x %f\n",
        &"ed.desktop".parse().unwrap(),
    )
    .unwrap();
    assert_eq!(
        open_argv(&e, "foot", Path::new("/tmp/a")).unwrap(),
        ["ed", "--icon", "ed", "--title", "My Ed", "--x", "/tmp/a"]
    );
    assert_eq!(
        launch_argv(&e, "foot").unwrap(),
        ["ed", "--icon", "ed", "--title", "My Ed", "--x"]
    );
}

#[test]
fn open_argv_fills_the_file_slot_with_the_path_bytes() {
    use std::os::unix::ffi::OsStrExt;
    let entry = |exec: &str, terminal: bool| {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=x\nExec={exec}\nTerminal={terminal}\n"
        );
        parse_desktop(&text, &"x.desktop".parse().unwrap()).unwrap()
    };
    let path = Path::new(std::ffi::OsStr::from_bytes(b"/home/u/it's a\xff.txt"));
    let open = |exec, terminal, term| -> Vec<Vec<u8>> {
        open_argv(&entry(exec, terminal), term, path)
            .unwrap()
            .iter()
            .map(|a| a.as_bytes().to_vec())
            .collect()
    };
    let p = path.as_os_str().as_bytes().to_vec();
    let b = |s: &str| s.as_bytes().to_vec();
    assert_eq!(
        open("ed --new %f --x", false, ""),
        [b("ed"), b("--new"), p.clone(), b("--x")]
    );
    assert_eq!(open("ed %F", false, ""), [b("ed"), p.clone()]);
    assert_eq!(
        open("web %u", false, ""),
        [b("web"), b("file:///home/u/it%27s%20a%FF.txt")]
    );
    assert_eq!(
        open("ed %f %f", false, ""),
        [b("ed"), p.clone()],
        "one file code"
    );
    assert_eq!(
        open("\"/opt/my ed\" -i %i", false, ""),
        [b("/opt/my ed"), b("-i")],
        "no file code takes no file, and no Icon drops %i"
    );
    assert_eq!(
        open("vim %F", true, "foot --title \"a b\""),
        [
            b("foot"),
            b("--title"),
            b("a b"),
            b("-e"),
            b("vim"),
            p.clone()
        ]
    );
}

#[test]
fn open_args_argv_puts_the_arguments_in_the_first_file_slot() {
    let entry = |exec: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName=x\nExec={exec}\n");
        parse_desktop(&text, &"x.desktop".parse().unwrap()).unwrap()
    };
    let open = |exec, args: &[&str]| -> Vec<String> {
        let args = args.iter().map(OsString::from).collect();
        open_args_argv(&entry(exec), "", args)
            .unwrap()
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    };
    assert_eq!(
        open("mail %u", &["-compose", "to=a"]),
        ["mail", "-compose", "to=a"]
    );
    assert_eq!(
        open("mail --open=%U %u", &["mailto:a@b"]),
        ["mail", "--open=mailto:a@b"],
        "one value stays inside its argument, and one file slot"
    );
    assert_eq!(
        open("flatpak run org.x.Mail @@u %u @@", &["-compose", "to=a"]),
        [
            "flatpak",
            "run",
            "org.x.Mail",
            "@@u",
            "-compose",
            "to=a",
            "@@"
        ]
    );
    assert_eq!(open("mail", &["-compose"]), ["mail"], "no file slot");
    assert!(open_args_argv(&entry("mail \"%u\""), "", Vec::new()).is_err());
}

#[test]
fn reopen_argv_puts_the_argument_in_the_file_slot_else_after_the_command() {
    let entry = |exec: &str, terminal: bool| {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=x\nExec={exec}\nTerminal={terminal}\n"
        );
        parse_desktop(&text, &"x.desktop".parse().unwrap()).unwrap()
    };
    let reopen = |exec, terminal, arg| -> Vec<String> {
        reopen_argv(&entry(exec, terminal), "foot", arg)
            .unwrap()
            .into_iter()
            .map(|a| a.into_string().unwrap())
            .collect()
    };
    assert_eq!(
        reopen("reprise-notepad %f --x", false, "/d/a b.txt"),
        ["reprise-notepad", "/d/a b.txt", "--x"]
    );
    assert_eq!(
        reopen("reprise-settings", false, "--page=power"),
        ["reprise-settings", "--page=power"]
    );
    assert_eq!(
        reopen("top %i", true, "-d1"),
        ["foot", "-e", "top", "-d1"],
        "inside the terminal's command"
    );
    assert!(reopen_argv(&entry("ed \"%f\"", false), "", "/a").is_err());
}

#[test]
fn a_shortcut_to_an_allowed_launcher_reaches_what_that_launcher_opens() {
    let t = tempfile::tempdir().unwrap();
    let launcher = |name: &str, exec: &str| {
        let path = t.path().join(format!("{name}.desktop"));
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n");
        write_launcher(&path, &text).ok().map(|()| path)
    };
    let to = |path: &Path| format!("/usr/bin/xdg-open {}", path.display());
    let Some(tool) = launcher("tool", "/bin/sh -c x") else {
        eprintln!("SKIPPED: {} takes no user xattrs", t.path().display());
        return;
    };
    use std::os::unix::fs::PermissionsExt;
    let argv = |r| match r {
        Reached::Shortcut(Ok(open)) => open.argv,
        other => panic!("{other:?}"),
    };
    let reached = |file: PathBuf| reached(file.into(), "");
    assert_eq!(argv(reached(tool.clone())), ["/bin/sh", "-c", "x"]);
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(
        reached(tool.clone()),
        Reached::File(tool.clone().into()),
        "one not allowed is a file, which asks"
    );
    let link = t.path().join("web.desktop");
    write_launcher(&link, &link_text("web", "https://example.org/").unwrap()).unwrap();
    assert_eq!(argv(reached(link)), ["xdg-open", "https://example.org/"]);
    if !Path::new("/usr/bin/xdg-open").exists() {
        eprintln!("SKIPPED: no xdg-open to plan with");
        return;
    }
    let doc = launcher("doc", &to(&tool)).unwrap();
    let doc2 = launcher("doc2", &to(&doc)).unwrap();
    assert_eq!(reached(doc2), Reached::File(tool.into()));
    let own = t.path().join("own.desktop");
    launcher("own", &to(&own)).unwrap();
    assert_eq!(
        reached(own.clone()),
        Reached::File(own.into()),
        "one that names itself ends"
    );
}

#[test]
fn a_document_shortcut_names_its_file_in_every_form_xdg_open_takes() {
    let entry = |exec: &str, terminal: bool| {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=x\nExec={exec}\nTerminal={terminal}\nPath=/d\n"
        );
        parse_desktop(&text, &"x.desktop".parse().unwrap()).unwrap()
    };
    let file = |exec: &str| {
        let argv = |terminal| launch_argv(&entry(exec, terminal), "foot").unwrap();
        let found = document_file(&argv(false), Some(Path::new("/d"))).unwrap();
        if found.is_some() {
            assert_eq!(argv(true), argv(false), "{exec} runs outside a terminal");
        }
        found
    };
    for (exec, path) in [
        ("xdg-open \"/home/u/My notes.txt\"", "/home/u/My notes.txt"),
        ("/usr/bin/xdg-open /home/u/a.exe", "/home/u/a.exe"),
        ("/usr//bin/xdg-open /home/u/a.exe", "/home/u/a.exe"),
        ("xdg-open file:///home/u/a%%20b.exe", "/home/u/a b.exe"),
        ("xdg-open file://localhost/home/u/a.exe", "/home/u/a.exe"),
        ("xdg-open file:/home/u/a.exe", "/home/u/a.exe"),
        ("xdg-open FILE:///home/u/a.exe", "/home/u/a.exe"),
        ("xdg-open file://", "/"),
        ("xdg-open a.exe", "/d/a.exe"),
        ("xdg-open ./a:b.exe", "/d/a:b.exe"),
        (r"xdg-open /home/u/My\\ a.exe", "/home/u/My a.exe"),
        (r"xdg\\-open /home/u/\\a.exe", "/home/u/a.exe"),
        (
            r"/usr/bin/xdg-ope\\n file\\:///home/u/a.exe",
            "/home/u/a.exe",
        ),
        // Read line by line, as xdg-open does.
        (
            "xdg-open \"https://x\\nfile:///a.exe\"",
            "/d/https:/x\nfile:/a.exe",
        ),
    ] {
        let doc = Document::from(PathBuf::from(path));
        assert_eq!(file(exec), Some(doc), "{exec}");
    }
    for (exec, path, part) in [
        ("file:///x/help.html#a%%20b", "/x/help.html", "#a%20b"),
        ("file:///x/help.html?q=1#b", "/x/help.html", "?q=1#b"),
        ("file:///x/50%%23.html", "/x/50#.html", ""),
        ("/x/help.html#b", "/x/help.html#b", ""),
    ] {
        let doc = Document {
            file: path.into(),
            part: part.into(),
        };
        assert_eq!(file(&format!("xdg-open {exec}")), Some(doc), "{exec}");
    }
    for exec in [
        "xdg-open https://example.org/a.exe",
        "xdg-open mailto:a@example.org",
        "xdg-open a.txt b.txt",
        "xdg-open",
        "gedit /home/u/a.txt",
        // A program of that name elsewhere runs as itself.
        "/home/u/Downloads/xdg-open /home/u/a.txt",
    ] {
        assert_eq!(file(exec), None, "{exec}");
    }
    for exec in ["xdg-open file://x/usr", "xdg-open file://a.exe"] {
        for terminal in [false, true] {
            let refused = launch_argv(&entry(exec, terminal), "foot").unwrap_err();
            assert!(matches!(*refused.why, Refusal::OtherComputer(_)), "{exec}");
        }
    }
    let own = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap();
    let here = format!("xdg-open file://{}/a.txt", own.trim());
    assert_eq!(file(&here), Some(PathBuf::from("/a.txt").into()));
}

#[test]
fn an_xdg_open_counts_by_every_path_that_leads_to_the_systems_own() {
    let t = tempfile::tempdir().unwrap();
    let at = |name: &str| t.path().join(name);
    for dir in ["bin", "home"] {
        std::fs::create_dir(at(dir)).unwrap();
        std::fs::write(at(dir).join("xdg-open"), "#!/bin/sh\n").unwrap();
    }
    std::os::unix::fs::symlink(at("bin"), at("sbin")).unwrap();
    std::fs::create_dir(at("local")).unwrap();
    std::os::unix::fs::symlink(at("bin/xdg-open"), at("local/xdg-open")).unwrap();
    let system = at("bin/xdg-open");
    let counts = |program: PathBuf| is_opener(&program, &[system.to_str().unwrap()]);
    assert!(counts("xdg-open".into()));
    for path in [
        "bin/xdg-open",
        "sbin/xdg-open",
        "local/xdg-open",
        "home/../bin/xdg-open",
    ] {
        assert!(counts(at(path)), "{path}");
    }
    assert!(
        !counts(at("home/xdg-open")),
        "a program of that name elsewhere"
    );
    assert!(!counts(at("gone/xdg-open")));
}

#[test]
fn an_address_keeps_its_part_for_a_program_that_takes_one_and_runs_nothing() {
    let app = |exec: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName=x\nExec={exec}\n");
        parse_desktop_any(&text, &"x.desktop".parse().unwrap()).unwrap()
    };
    let doc = Document {
        file: "/x/a b.html".into(),
        part: "#part".into(),
    };
    let open = |exec: &str, mime: &str| {
        let open = crate::props::open_document(&doc, Some(mime), &app(exec), "foot");
        open.unwrap().argv
    };
    assert_eq!(
        open("web %u", "text/html"),
        ["web", "file:///x/a%20b.html#part"]
    );
    assert_eq!(open("web %f", "text/html"), ["web", "/x/a b.html"]);
    assert_eq!(
        open("wine %u", "application/x-msdownload"),
        ["wine", "file:///x/a%20b.html"]
    );
}

#[test]
fn a_program_started_by_its_id_is_no_document_shortcut() {
    let argv = |exec: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName=x\nExec={exec}\n");
        let entry = parse_desktop_any(&text, &"x.desktop".parse().unwrap()).unwrap();
        program_argv(&entry, "foot").map_err(|refused| *refused.why)
    };
    assert_eq!(argv("reprise-sound").unwrap(), ["reprise-sound"]);
    assert_eq!(argv("xdg-open /home/u/a.exe"), Err(Refusal::Document));
}

#[test]
fn a_name_with_no_type_and_no_extension_is_typed_by_its_contents() {
    let t = tempfile::tempdir().unwrap();
    let globs = MimeDb::parse(["50:text/x-login-note:*.note\n"]);
    let mime = |name: &str, bytes: &[u8]| {
        let file = t.path().join(name);
        std::fs::write(&file, bytes).unwrap();
        mime_of_file(&globs, &file)
    };
    let text = Some("text/plain".to_string());
    assert_eq!(mime("COPYING", b"The licence\n\tof \xc3\xa9"), text);
    let cut = [vec![b'a'; 4095], "\u{e9}".into()].concat();
    assert_eq!(mime("cut", &cut), text, "read up to inside a character");
    assert_eq!(mime("a.note", b"x").as_deref(), Some("text/x-login-note"));
    for (name, bytes) in [
        ("a.odd", &b"text"[..]),
        ("empty", b""),
        ("tool", b"\x7fELF\x02\x01\x01\0"),
        ("setup", b"MZ"),
        ("latin", b"caf\xe9 au lait"),
    ] {
        assert_eq!(mime(name, bytes), None, "{name}");
    }
}

#[test]
fn parses_icon_and_startup_wm_class() {
    let e = parse_desktop(FIREFOX, &"firefox.desktop".parse().unwrap()).unwrap();
    assert_eq!(e.icon.as_deref(), Some("firefox"));
    assert_eq!(e.startup_wm_class, None);
    let e = parse_desktop(
        "[Desktop Entry]\nType=Application\nName=Code\nExec=code\nIcon=/opt/code/code.png\nStartupWMClass=Code\n",
        &"code.desktop".parse().unwrap(),
    )
    .unwrap();
    assert_eq!(e.icon.as_deref(), Some("/opt/code/code.png"));
    assert_eq!(e.startup_wm_class.as_deref(), Some("Code"));
}

#[test]
fn icon_for_app_id_matches_id_then_wm_class() {
    let entries = vec![
        parse_desktop(FIREFOX, &"org.mozilla.firefox.desktop".parse().unwrap()).unwrap(),
        parse_desktop(
            "[Desktop Entry]\nType=Application\nName=Code\nExec=code\nIcon=vscode\nStartupWMClass=Code\n",
            &"code-oss.desktop".parse().unwrap(),
        )
        .unwrap(),
        parse_desktop(
            "[Desktop Entry]\nType=Application\nName=NoIcon\nExec=x\nStartupWMClass=x\n",
            &"x.desktop".parse().unwrap(),
        )
        .unwrap(),
    ];
    assert_eq!(
        icon_for_app_id(&entries, &AppId::new("org.mozilla.firefox").unwrap()),
        Some("firefox")
    );
    assert_eq!(
        icon_for_app_id(&entries, &AppId::new("ORG.MOZILLA.FIREFOX").unwrap()),
        Some("firefox")
    );
    assert_eq!(
        icon_for_app_id(&entries, &AppId::new("Code").unwrap()),
        Some("vscode")
    );
    assert_eq!(
        icon_for_app_id(&entries, &AppId::new("code").unwrap()),
        Some("vscode")
    );
    assert_eq!(icon_for_app_id(&entries, &AppId::new("x").unwrap()), None);
    assert_eq!(
        icon_for_app_id(&entries, &AppId::new("nothing").unwrap()),
        None
    );
    assert_eq!(AppId::new(""), None);
}

#[test]
fn icon_for_app_id_prefers_the_id_match_over_a_class_match() {
    let entries = vec![
        parse_desktop(
            "[Desktop Entry]\nType=Application\nName=Wrapper\nExec=w\nIcon=wrapper\nStartupWMClass=code\n",
            &"wrapper.desktop".parse().unwrap(),
        )
        .unwrap(),
        parse_desktop(
            "[Desktop Entry]\nType=Application\nName=Code\nExec=code\nIcon=vscode\n",
            &"code.desktop".parse().unwrap(),
        )
        .unwrap(),
    ];
    assert_eq!(
        icon_for_app_id(&entries, &AppId::new("code").unwrap()),
        Some("vscode")
    );
}

#[test]
fn scan_orders_and_overrides() {
    let base = std::env::temp_dir().join(format!("reprise-apps-{}", std::process::id()));
    let user = base.join("user");
    let sys = base.join("sys");
    std::fs::create_dir_all(&user).unwrap();
    std::fs::create_dir_all(&sys).unwrap();
    std::fs::write(
        sys.join("b.desktop"),
        "[Desktop Entry]\nType=Application\nName=beta\nExec=b\n",
    )
    .unwrap();
    std::fs::write(
        sys.join("a.desktop"),
        "[Desktop Entry]\nType=Application\nName=Alpha\nExec=a-sys\n",
    )
    .unwrap();
    std::fs::write(
        user.join("a.desktop"),
        "[Desktop Entry]\nType=Application\nName=alpha\nExec=a-user\n",
    )
    .unwrap();
    std::fs::write(
        sys.join("c.desktop"),
        "[Desktop Entry]\nType=Application\nName=gamma\nExec=c-sys\n",
    )
    .unwrap();
    std::fs::write(
        user.join("c.desktop"),
        "[Desktop Entry]\nType=Application\nName=gamma\nExec=c-user\nHidden=true\n",
    )
    .unwrap();
    std::fs::write(sys.join("notes.txt"), "ignored").unwrap();
    let list = scan(&[user.clone(), sys.clone()]);
    assert_eq!(
        list.iter()
            .map(|e| e.exec_line.as_str())
            .collect::<Vec<_>>(),
        vec!["a-user", "b"]
    );
    assert_eq!(list[0].name, "alpha");
    std::fs::remove_dir_all(&base).unwrap();
}

fn write_entry(path: &Path, exec: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = format!("[Desktop Entry]\nType=Application\nName={exec}\nExec={exec}\n");
    std::fs::write(path, text).unwrap();
}

#[test]
fn a_nested_entry_takes_its_dash_joined_id_and_earlier_dirs_shadow_it() {
    let base = tempfile::tempdir().unwrap();
    let user = base.path().join("user");
    let sys = base.path().join("sys");
    write_entry(&user.join("wine/Programs/Test/Test App.desktop"), "test");
    write_entry(&sys.join("wine-Programs-Test-Test App.desktop"), "shadowed");
    write_entry(&sys.join("kde4/old.desktop"), "old");
    write_entry(&user.join("x-y.desktop"), "top");
    write_entry(&user.join("x/y.desktop"), "nested");
    let ids = |list: Vec<AppEntry>| {
        let mut v: Vec<(String, String)> = list
            .into_iter()
            .map(|e| (e.id.to_string(), e.exec_line))
            .collect();
        v.sort();
        v
    };
    assert_eq!(
        ids(scan(&[user.clone(), sys.clone()])),
        [
            ("kde4-old.desktop".into(), "old".into()),
            ("wine-Programs-Test-Test App.desktop".into(), "test".into()),
            ("x-y.desktop".into(), "top".into()),
        ]
    );
    let dirs = [user.clone(), sys.clone()];
    assert_eq!(
        find_file_in(
            &dirs,
            &"wine-Programs-Test-Test App.desktop".parse().unwrap()
        ),
        Some(user.join("wine/Programs/Test/Test App.desktop"))
    );
    assert_eq!(
        find_file_in(&dirs, &"kde4-old.desktop".parse().unwrap()),
        Some(sys.join("kde4/old.desktop"))
    );
    assert_eq!(
        find_file_in(&dirs, &"x-y.desktop".parse().unwrap()),
        Some(user.join("x-y.desktop"))
    );
    assert_eq!(
        find_file_in(&dirs, &"wine-Programs-Gone.desktop".parse().unwrap()),
        None
    );
    let (apps, files) = scan_files(&dirs);
    assert_eq!(files.len(), apps.len());
    for a in &apps {
        assert_eq!(
            Some(&files[&a.id].path),
            find_file_in(&dirs, &a.id).as_ref(),
            "the scan keeps {} where find_file_in finds it",
            a.id
        );
    }
}

#[test]
fn a_scanned_entry_keeps_its_subtitle_and_comment() {
    let dir = tempfile::tempdir().unwrap();
    let text = "[Desktop Entry]\nType=Application\nName=Writer\nGenericName=Word Processor\n\
                Comment=Write letters\nExec=writer\n";
    std::fs::write(dir.path().join("writer.desktop"), text).unwrap();
    write_entry(&dir.path().join("plain.desktop"), "plain");
    let (_, files) = scan_files(&[dir.path().to_path_buf()]);
    let writer = &files[&"writer.desktop".parse().unwrap()];
    assert_eq!(writer.subtitle.as_deref(), Some("Word Processor"));
    assert_eq!(writer.comment, "Write letters");
    let plain = &files[&"plain.desktop".parse().unwrap()];
    assert_eq!(
        (plain.subtitle.as_deref(), plain.comment.as_str()),
        (None, "")
    );
}

#[test]
fn a_linked_desktop_file_is_read_on_its_own_thread() {
    let t = tempfile::tempdir().unwrap();
    let (apps, store) = (t.path().join("applications"), t.path().join("store"));
    std::fs::create_dir_all(&apps).unwrap();
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("vlc.desktop"), FIREFOX.replace("Firefox", "VLC")).unwrap();
    std::os::unix::fs::symlink(store.join("vlc.desktop"), apps.join("vlc.desktop")).unwrap();
    std::fs::write(apps.join("firefox.desktop"), FIREFOX).unwrap();

    let (found, files) = merge_dirs([&scan_dir(&apps)]);
    let names: Vec<&str> = found.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["Firefox", "VLC"]);
    assert_eq!(
        linked::listed(&apps.join("vlc.desktop")),
        Some(false),
        "the link is read on its own and not polled"
    );
    assert_eq!(
        linked::listed(&apps),
        None,
        "its folder is not listed again"
    );
    let vlc = &files[&"vlc.desktop".parse::<DesktopId>().unwrap()];
    assert!(
        !vlc.linked,
        "a linked file in a plain folder is no folder below a link"
    );
}

#[test]
fn a_linked_desktop_file_that_hangs_holds_none_of_the_others() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static OPEN: AtomicBool = AtomicBool::new(false);
    let t = tempfile::tempdir().unwrap();
    let links = ["a.desktop", "dead.desktop", "b.desktop"]
        .map(|n| (n.parse::<DesktopId>().unwrap(), n.to_string()));
    let read = |p: &Path| {
        while p.ends_with("dead.desktop") && !OPEN.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Some(p.file_name()?.to_str()?.to_string())
    };
    let texts = |found: Vec<(DesktopId, PathBuf, Text)>| -> Vec<Option<String>> {
        (found.into_iter())
            .map(|(_, _, text)| match text {
                Text::Read(text) => text,
                Text::Unread => panic!("a linked file is read"),
            })
            .collect()
    };
    let shown = [
        Some("a.desktop".to_string()),
        None,
        Some("b.desktop".to_string()),
    ];

    assert_eq!(texts(linked_files(t.path(), links.to_vec(), read)), shown);
    let again = std::time::Instant::now();
    assert_eq!(texts(linked_files(t.path(), links.to_vec(), read)), shown);
    assert!(
        again.elapsed() < reprisexdg::worker::WAIT / 2,
        "a later walk skips the hung file at once"
    );
    OPEN.store(true, Ordering::SeqCst);
}

#[test]
fn a_symlink_loop_below_an_applications_dir_is_read_once() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("applications");
    write_entry(&dir.join("vendor/app.desktop"), "app");
    std::os::unix::fs::symlink(&dir, dir.join("vendor/loop")).unwrap();
    let list = scan(std::slice::from_ref(&dir));
    assert_eq!(list.len(), 1, "{list:?}");
    assert_eq!(list[0].id, "vendor-app.desktop");
    assert_eq!(entry_folders(&dir), [dir.clone(), dir.join("vendor")]);
}

#[test]
fn a_huge_tree_below_an_applications_dir_is_watched_in_part_and_read_whole() {
    let base = tempfile::tempdir().unwrap();
    let dir = base.path().join("applications");
    for i in 0..MAX_WATCHED {
        std::fs::create_dir_all(dir.join(format!("tree/{i:04}"))).unwrap();
    }
    write_entry(&dir.join("wine/app.desktop"), "app");
    let watched = entry_folders(&dir);
    assert_eq!(watched.len(), MAX_WATCHED);
    let above: Vec<_> = watched[..3].iter().collect();
    assert_eq!(above[0], &dir);
    assert!(above.contains(&&dir.join("tree")) && above.contains(&&dir.join("wine")));
    assert_eq!(scan(std::slice::from_ref(&dir)).len(), 1);
}

/// Starts a listing of `link` that answers nothing until `open` is set.
fn hung_until(open: &'static std::sync::atomic::AtomicBool, link: &Path) {
    let job = || {
        while !open.load(std::sync::atomic::Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        Linked::read(Path::new("/nowhere"), String::new(), 0, Seen::new())
    };
    assert!(linked::list(link, job).is_none());
}

#[test]
fn a_link_below_a_link_is_listed_on_its_own_and_shown_in_the_first_scan() {
    let base = tempfile::tempdir().unwrap();
    let [apps, store, deep] = ["applications", "store", "deep"].map(|n| base.path().join(n));
    write_entry(&store.join("app.desktop"), "app");
    write_entry(&deep.join("deep.desktop"), "deep");
    std::fs::create_dir_all(&apps).unwrap();
    std::os::unix::fs::symlink(&store, apps.join("remote")).unwrap();
    std::os::unix::fs::symlink(&deep, store.join("inner")).unwrap();
    let inner = apps.join("remote/inner");
    let ids = |list: Vec<AppEntry>| {
        list.into_iter()
            .map(|a| a.id.to_string())
            .collect::<Vec<_>>()
    };

    assert_eq!(
        ids(scan(std::slice::from_ref(&apps))),
        ["remote-app.desktop", "remote-inner-deep.desktop"]
    );
    assert_eq!(
        linked::listed(&inner),
        Some(true),
        "the inner link is listed on its own and polled"
    );
}

#[test]
fn a_mount_point_in_an_applications_dir_is_listed_on_its_own() {
    let base = tempfile::tempdir().unwrap();
    let apps = base.path().join("applications");
    write_entry(&apps.join("drive/app.desktop"), "app");
    let real = std::fs::canonicalize(&apps).unwrap().join("drive");
    let mut reached = Vec::new();
    let folders = walk_from(
        &apps,
        String::new(),
        0,
        &mut Seen::new(),
        &mut reached,
        Walking::Top,
        &[real],
    );
    let drive = apps.join("drive");
    assert_eq!(reached, std::slice::from_ref(&drive));
    assert_eq!(
        linked::listed(&drive),
        Some(true),
        "listed on a thread and polled"
    );
    let linked: Vec<_> = (folders.iter())
        .filter(|f| f.linked)
        .flat_map(|f| f.files.iter().map(|(id, _, _)| id.to_string()))
        .collect();
    assert_eq!(linked, ["drive-app.desktop"]);
}

#[test]
fn find_file_walks_only_the_folders_its_id_names_and_skips_a_hung_link() {
    use std::sync::atomic::{AtomicBool, Ordering};
    static OPEN: AtomicBool = AtomicBool::new(false);
    let base = tempfile::tempdir().unwrap();
    let (apps, store) = (base.path().join("applications"), base.path().join("store"));
    write_entry(&apps.join("local.desktop"), "local");
    write_entry(&store.join("app.desktop"), "app");
    for name in ["dead", "other", "remote"] {
        std::os::unix::fs::symlink(&store, apps.join(name)).unwrap();
    }
    let dirs = [apps.clone()];
    let find = |id: &str| find_file_in(&dirs, &id.parse().unwrap());

    assert_eq!(find("local.desktop"), Some(apps.join("local.desktop")));
    assert_eq!(find("missing.desktop"), None);
    assert_eq!(
        find("remote-app.desktop"),
        Some(apps.join("remote/app.desktop"))
    );
    assert_eq!(linked::listed(&apps.join("remote")), Some(true));
    assert_eq!(
        linked::listed(&apps.join("other")),
        None,
        "a link the id does not name is never listed"
    );

    hung_until(&OPEN, &apps.join("dead"));
    let started = std::time::Instant::now();
    assert_eq!(
        find("dead-app.desktop"),
        None,
        "nothing behind the hung link"
    );
    assert!(
        started.elapsed() < reprisexdg::worker::WAIT / 2,
        "the hung link is skipped at once"
    );
    OPEN.store(true, Ordering::SeqCst);
}

#[test]
fn a_linked_listing_in_another_order_and_numbering_runs_no_hooks() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};
    let base = tempfile::tempdir().unwrap();
    let (a, b) = (base.path().join("a"), base.path().join("b"));
    for (dir, names) in [(&a, ["x", "y", "z"]), (&b, ["z", "y", "x"])] {
        for n in names {
            write_entry(&dir.join(format!("{n}.desktop")), n);
            write_entry(&dir.join(format!("sub{n}/{n}.desktop")), n);
        }
    }
    let read = |dir: &Path| Linked::read(dir, "remote-".into(), 1, Seen::new());
    assert!(read(&a) == read(&b), "the same programs compare equal");

    let key = base.path().join("applications/remote");
    let hooks = Arc::new(AtomicUsize::new(0));
    let (counted, watched) = (hooks.clone(), key.clone());
    when_linked_folder_answers(move |p| {
        if p == watched {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    });
    let slow = |dir: PathBuf| {
        move || {
            std::thread::sleep(reprisexdg::worker::WAIT + Duration::from_millis(300));
            Linked::read(&dir, "remote-".into(), 1, Seen::new())
        }
    };
    let end = Instant::now() + Duration::from_secs(10);
    assert!(linked::list(&key, slow(a)).is_none());
    while hooks.load(Ordering::SeqCst) == 0 && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(hooks.load(Ordering::SeqCst), 1, "the first answer rescans");
    assert!(linked::list(&key, slow(b)).is_some(), "the last answer");
    linked::settled(&key);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        hooks.load(Ordering::SeqCst),
        1,
        "the same programs in another order rescan nothing"
    );
}

#[test]
fn group_files_apps_by_first_matching_category() {
    let app = |name: &str, cats: &[&str]| AppEntry {
        plain_name: None,
        name: name.into(),
        exec_line: name.to_lowercase(),
        terminal: false,
        id: format!("{name}.desktop").parse().unwrap(),
        icon: None,
        startup_wm_class: None,
        categories: cats.iter().map(|c| c.to_string()).collect(),
        mime_types: Vec::new(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    };
    let apps = [
        app("Zed", &["Development", "Utility"]),
        app("Firefox", &["Network", "WebBrowser"]),
        app("Calc", &["Utility"]),
        app("Mystery", &[]),
        app("Chess", &["Game", "BoardGame"]),
        app("Alacritty", &["System", "TerminalEmulator"]),
    ];
    let groups = group(&apps);
    let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Accessories",
            "Games",
            "Internet",
            "Programming",
            "System Tools",
            "Other"
        ]
    );
    assert_eq!(groups[3].apps, [0], "Zed: the first category wins");
    assert_eq!(groups[5].apps, [3], "Mystery");
    assert!(group(&[]).is_empty());
}

#[test]
fn reprise_s_own_paint_files_in_accessories_and_a_third_party_graphics_utility_app_in_graphics() {
    let app = |name: &str, id: &str, cats: &[&str]| AppEntry {
        plain_name: None,
        name: name.into(),
        exec_line: name.to_lowercase(),
        terminal: false,
        id: id.parse().unwrap(),
        icon: None,
        startup_wm_class: None,
        categories: cats.iter().map(|c| c.to_string()).collect(),
        mime_types: Vec::new(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    };
    let apps = [
        app(
            "Paint",
            "reprise-paint.desktop",
            &["Utility", "Graphics", "RasterGraphics"],
        ),
        app("Krita", "krita.desktop", &["Graphics", "Utility"]),
    ];
    let groups = group(&apps);
    let folder = |i: usize| {
        groups
            .iter()
            .find(|g| g.apps.contains(&i))
            .unwrap()
            .name
            .as_str()
    };
    assert_eq!(folder(0), "Accessories");
    assert_eq!(folder(1), "Graphics");
}

#[test]
fn entries_of_one_name_all_list_reprise_s_own_first_and_each_with_its_maker() {
    let dir = tempfile::tempdir().unwrap();
    for (id, name) in [
        ("org.gnome.Calculator", "Calculator"),
        ("reprise-calc", "Calculator"),
        ("z-paint", "Paint"),
        ("a-paint", "Paint"),
        ("notes", "Notes"),
    ] {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={id}\nCategories=Utility;\n"
        );
        std::fs::write(dir.path().join(format!("{id}.desktop")), text).unwrap();
    }
    let apps = scan(&[dir.path().to_path_buf()]);
    let stems: Vec<&str> = apps.iter().map(|a| a.id.stem()).collect();
    assert_eq!(
        stems,
        [
            "reprise-calc",
            "org.gnome.Calculator",
            "notes",
            "a-paint",
            "z-paint"
        ],
        "of a name Reprise's own first, then by id"
    );
    assert_eq!(one_per_name(&apps), [true, false, true, true, false]);
    let groups = group(&apps);
    assert_eq!(
        groups[0].apps,
        [0, 1, 2, 3, 4],
        "Accessories lists every entry"
    );
    assert_eq!(
        groups[0].names,
        [
            "Calculator (Reprise)",
            "Calculator (GNOME)",
            "Notes",
            "Paint (a-paint)",
            "Paint (z-paint)"
        ]
    );
}

#[test]
fn the_start_menu_files_reprises_picture_programs_under_graphics() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/apps");
    let (apps, _) = scan_files(&[dir]);
    for id in ["reprise-paint.desktop", "reprise-imageviewer.desktop"] {
        let app = apps.iter().find(|a| a.id == id).expect(id);
        assert_eq!(folder_of(app), "Graphics", "{id}");
    }
}

#[test]
fn a_menu_tells_apart_a_name_its_folders_share() {
    let apps = [
        AppEntry {
            categories: vec!["Utility".into()],
            ..typed_entry("reprise-imageviewer.desktop", "Image Viewer", &[])
        },
        AppEntry {
            categories: vec!["Graphics".into()],
            ..typed_entry("org.gnome.Loupe.desktop", "Image Viewer", &[])
        },
    ];
    let groups = group(&apps);
    let names: Vec<(&str, &[String])> = (groups.iter())
        .map(|g| (g.name.as_str(), g.names.as_slice()))
        .collect();
    assert_eq!(
        names,
        [
            ("Accessories", &["Image Viewer (Reprise)".to_string()][..]),
            ("Graphics", &["Image Viewer (GNOME)".to_string()][..]),
        ]
    );
}

#[test]
fn run_finds_the_start_menus_pick_by_its_whole_name_without_case() {
    let apps = [
        typed_entry("org.gnome.Calculator.desktop", "Calculator", &[]),
        typed_entry("reprise-calc.desktop", "Calculator", &[]),
        typed_entry("z-paint.desktop", "Paint", &[]),
        typed_entry("a-paint.desktop", "Paint", &[]),
        typed_entry("a-taskmgr.desktop", "task manager", &[]),
        typed_entry("reprise-taskmgr.desktop", "Task Manager", &[]),
        AppEntry {
            shown: false,
            ..typed_entry("hidden.desktop", "Hidden", &[])
        },
    ];
    assert_eq!(named(&apps, "calculator"), Some(1), "Reprise's own first");
    assert_eq!(named(&apps, "PAINT"), Some(3), "then the lower id");
    assert_eq!(
        named(&apps, " task   MANAGER "),
        Some(5),
        "of names alike but for case, Reprise's own"
    );
    assert_eq!(named(&apps, "task"), None, "the whole name only");
    assert_eq!(named(&apps, "hidden"), None, "a listed entry only");
    assert_eq!(named(&apps, ""), None);
}

#[test]
fn run_matches_a_translated_name_before_a_name_as_written() {
    let apps = [
        AppEntry {
            plain_name: Some("Editor".into()),
            ..typed_entry("other-editor.desktop", "Bearbeiter", &[])
        },
        AppEntry {
            plain_name: Some("Notepad".into()),
            ..typed_entry("reprise-notepad.desktop", "Editor", &[])
        },
    ];
    assert_eq!(named(&apps, "editor"), Some(1));
    assert_eq!(named(&apps, "notepad"), Some(1));
    assert_eq!(named(&apps, "bearbeiter"), Some(0));
}

/// The stems of the Control Panel's rows of `apps`.
fn control_panel_stems(apps: &[AppEntry]) -> Vec<&str> {
    (control_panel(apps).into_iter())
        .map(|i| apps[i].id.stem())
        .collect()
}

#[test]
fn control_panel_lists_reprise_s_program_for_a_job_and_leaves_out_another_s() {
    let apps = control_panel_apps();
    let stems = control_panel_stems(&apps);
    for gone in [
        "cups",
        "org.example.Mixer",
        "org.pulseaudio.pavucontrol",
        "system-config-printer",
    ] {
        assert!(!stems.contains(&gone), "{gone} is left out: {stems:?}");
    }
    assert!(stems.contains(&"reprise-printers") && stems.contains(&"reprise-volume"));
    let no_volume: Vec<AppEntry> = (apps.iter())
        .filter(|a| a.id.stem() != "reprise-volume")
        .cloned()
        .collect();
    let stems = control_panel_stems(&no_volume);
    assert!(
        stems.contains(&"org.example.Mixer") && stems.contains(&"org.pulseaudio.pavucontrol"),
        "with no mixer of Reprise's, the mixers stay: {stems:?}"
    );
}

#[test]
fn control_panel_keeps_a_program_with_a_job_reprise_s_lacks() {
    let apps = control_panel_apps();
    let stems = control_panel_stems(&apps);
    assert!(stems.contains(&"hp-toolbox"), "Printing and Scanning");
    assert!(stems.contains(&"scope-panel"), "Mixer and HardwareSettings");
}

#[test]
fn control_panel_keeps_a_program_with_only_a_broad_settings_category() {
    let apps = control_panel_apps();
    assert!(
        control_panel_stems(&apps).contains(&"nvidia-settings"),
        "HardwareSettings alone, next to Bluetooth Devices filed under it"
    );
}

#[test]
fn control_panel_lists_settings_entries_only_and_every_one_of_a_name() {
    let mut apps = control_panel_apps();
    let stems = control_panel_stems(&apps);
    assert!(stems.contains(&"b-displays"), "{stems:?}");
    assert!(!stems.contains(&"a-displays"), "not a Settings entry");
    apps.push(AppEntry {
        id: "org.example.Printers.desktop".parse().unwrap(),
        categories: split_list(Some("Settings;HardwareSettings;Printing;Scanning;")),
        ..apps[8].clone()
    });
    let stems = control_panel_stems(&apps);
    assert!(
        stems.contains(&"reprise-printers") && stems.contains(&"org.example.Printers"),
        "another Printers with a job of its own stays: {stems:?}"
    );
}

/// Control Panel candidates, sorted by name as the index is.
fn control_panel_apps() -> Vec<AppEntry> {
    let app = |name: &str, id: &str, categories: &str| AppEntry {
        plain_name: None,
        name: name.into(),
        exec_line: name.to_lowercase(),
        terminal: false,
        id: id.parse().unwrap(),
        icon: None,
        startup_wm_class: None,
        categories: split_list(Some(categories)),
        mime_types: Vec::new(),
        shown: true,
        path: None,
        actions: Vec::new(),
        dbus_activatable: false,
        origin: None,
        added_from: None,
    };
    vec![
        app(
            "Bluetooth Devices",
            "reprise-bluetooth.desktop",
            "Settings;HardwareSettings;",
        ),
        app(
            "Device Manager",
            "hp-toolbox.desktop",
            "Settings;HardwareSettings;Printing;Scanning;",
        ),
        app("Displays", "a-displays.desktop", "Utility;"),
        app(
            "Displays",
            "b-displays.desktop",
            "Settings;DesktopSettings;",
        ),
        app(
            "GPU Settings",
            "nvidia-settings.desktop",
            "Settings;HardwareSettings;",
        ),
        app(
            "Manage Printing",
            "cups.desktop",
            "System;Settings;Printing;HardwareSettings;X-Red-Hat-Base;",
        ),
        app(
            "Mixer",
            "org.example.Mixer.desktop",
            "AudioVideo;Audio;Mixer;Qt;Settings;",
        ),
        app(
            "Print Settings",
            "system-config-printer.desktop",
            "System;Settings;HardwareSettings;Printing;GTK;",
        ),
        app(
            "Printers",
            "reprise-printers.desktop",
            "Settings;HardwareSettings;Printing;",
        ),
        app(
            "Scope Panel",
            "scope-panel.desktop",
            "AudioVideo;Audio;Mixer;HardwareSettings;Settings;",
        ),
        app(
            "Volume Control",
            "org.pulseaudio.pavucontrol.desktop",
            "AudioVideo;Audio;Mixer;GTK;Settings;X-XFCE-SettingsDialog;X-XFCE-HardwareSettings;",
        ),
        app(
            "Volume Control",
            "reprise-volume.desktop",
            "AudioVideo;Audio;Mixer;Settings;",
        ),
    ]
}

#[test]
fn mime_db_answers_per_table_in_order() {
    let db = MimeDb::parse([
        "50:text/x-mine:*.txt\n",
        "50:text/plain:*.txt\n50:text/x-c:*.c:cs\n",
    ]);
    assert_eq!(db.mime_of_name("A.TXT").as_deref(), Some("text/x-mine"));
    assert_eq!(db.mime_of_name("main.c").as_deref(), Some("text/x-c"));
    assert_eq!(db.mime_of_name("MAIN.C"), None);
    assert!(MimeDb::empty().is_empty());
    assert_eq!(MimeDb::empty().mime_of_name("a.txt"), None);
}

#[test]
fn mime_description_is_memoised() {
    let db = MimeDb::empty();
    let first = db.description("application/x-reprise-no-such-type");
    assert_eq!(first, None);
    assert!(
        db.descriptions
            .lock()
            .unwrap()
            .contains_key("application/x-reprise-no-such-type")
    );
}

#[test]
fn mime_globs_pick_the_heaviest_longest_match() {
    let globs = "# comment\n50:text/plain:*.txt\n50:text/x-readme:readme\n\
                 80:text/html:*.htm\n50:text/html:*.html\n\
                 55:application/x-perl:*.pl\n50:text/x-c:*.c:cs\n\
                 50:text/x-makefile:makefile\n60:application/x-tar:*.tar.gz\n\
                 50:application/gzip:*.gz\n";
    assert_eq!(
        mime_from_globs(globs, "Notes.TXT").as_deref(),
        Some("text/plain")
    );
    assert_eq!(
        mime_from_globs(globs, "index.html").as_deref(),
        Some("text/html")
    );
    assert_eq!(
        mime_from_globs(globs, "README").as_deref(),
        Some("text/x-readme")
    );
    assert_eq!(
        mime_from_globs(globs, "a.tar.gz").as_deref(),
        Some("application/x-tar")
    );
    assert_eq!(
        mime_from_globs(globs, "main.c").as_deref(),
        Some("text/x-c")
    );
    assert_eq!(mime_from_globs(globs, "MAIN.C"), None);
    assert_eq!(mime_from_globs(globs, "photo.jpg"), None);
}

#[test]
fn mime_folders_under_home_come_last_in_their_order() {
    let p = |s: &str| PathBuf::from(s);
    let dirs = vec![
        p("/home/u/.local/share/flatpak/exports/share"),
        p("/usr/local/share"),
        p("/data/u/extra"),
        p("/usr/share"),
    ];
    let (outside, under) = split_home(Some(p("/data/u")), dirs, Some(Path::new("/home/u")));
    assert_eq!(
        outside,
        [p("/usr/local/share/mime"), p("/usr/share/mime")],
        "the system folders, in XDG order"
    );
    assert_eq!(
        under,
        [
            p("/data/u/mime"),
            p("/home/u/.local/share/flatpak/exports/share/mime"),
            p("/data/u/extra/mime"),
        ],
        "the data home, then the XDG folders under home or the data home"
    );
}

#[test]
fn mime_globs_match_dotless_suffixes_and_break_ties_by_line_order() {
    let globs = "50:application/x-trash:*~\n50:text/x-suffix:*a.b\n\
                 50:text/x-literal:a.b\n50:text/x-upper:*.C:cs\n";
    assert_eq!(
        mime_from_globs(globs, "notes.txt~").as_deref(),
        Some("application/x-trash")
    );
    assert_eq!(
        mime_from_globs(globs, "a.b").as_deref(),
        Some("text/x-suffix"),
        "equal weight and length: the earlier line"
    );
    assert_eq!(
        mime_from_globs(globs, "Main.C").as_deref(),
        Some("text/x-upper")
    );
}

#[test]
fn mime_globs_prefer_a_case_exact_match_over_a_folded_one() {
    let globs = "50:text/x-c++src:*.C:cs\n50:text/x-c++src:*.C\n\
                 50:text/x-csrc:*.c:cs\n50:text/x-csrc:*.c\n";
    let cases = [
        ("main.c", Some("text/x-csrc")),
        ("main.C", Some("text/x-c++src")),
        ("MAIN.c", Some("text/x-csrc")),
    ];
    for (name, mime) in cases {
        assert_eq!(mime_from_globs(globs, name).as_deref(), mime, "{name}");
    }
}

#[test]
fn mime_globs_fold_mixed_case_patterns_and_prefer_longer_dotted_suffixes() {
    let user = "50:text/x-user:*.Notes\n";
    let system = "50:text/x-notes:*.notes\n50:application/x-compressed-tar:*.tar.GZ\n\
                  50:application/gzip:*.gz\n50:text/x-cmake:CMakeLists.txt\n\
                  50:text/plain:*.txt\n50:text/x-greek:*.ΣΤ\n60:text/x-upper:*.TXT:cs\n";
    let db = MimeDb::parse([user, system]);
    let cases = [
        ("today.notes", Some("text/x-user")),
        ("TODAY.NOTES", Some("text/x-user")),
        ("backup.TAR.gz", Some("application/x-compressed-tar")),
        ("backup.tar.gz.part", None),
        ("only.gz", Some("application/gzip")),
        ("CMAKELISTS.txt", Some("text/x-cmake")),
        ("a.TXT", Some("text/x-upper")),
        ("a.Txt", Some("text/plain")),
        ("βιβλίο.στ", Some("text/x-greek")),
        ("tar.gz", Some("application/gzip")),
    ];
    for (name, mime) in cases {
        assert_eq!(db.mime_of_name(name).as_deref(), mime, "{name}");
    }
    let ext = db.extensions();
    assert_eq!(
        ext.get("application/x-compressed-tar").map(String::as_str),
        Some(".tar.gz")
    );
    assert_eq!(ext.get("text/x-user").map(String::as_str), Some(".notes"));
}

#[test]
fn a_types_extension_is_its_heaviest_suffix() {
    let user = "50:text/x-c:*.cc\n";
    let system = "50:text/x-c:*.c\n60:text/plain:*.txt\n50:text/plain:*.asc\n\
                  50:image/jpeg:*.jpg\n50:image/jpeg:*.jpeg\n50:text/x-makefile:makefile\n";
    let ext = MimeDb::parse([user, system]).extensions();
    assert_eq!(ext.get("text/plain").map(String::as_str), Some(".txt"));
    assert_eq!(ext.get("image/jpeg").map(String::as_str), Some(".jpg"));
    assert_eq!(ext.get("text/x-c").map(String::as_str), Some(".cc"));
    assert_eq!(
        ext.get("text/x-makefile"),
        None,
        "a literal name is no extension"
    );
}

#[test]
fn mime_globs_parse_again_only_when_a_file_changes() {
    let dir = std::env::temp_dir().join(format!("reprisefs-globs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("globs2");
    let mut globs = MimeGlobs::at(vec![dir.join("missing"), file.clone()]);
    let mime = |g: &mut MimeGlobs| g.current().mime_of_name("a.txt");
    assert_eq!(mime(&mut globs), None, "no file yet: no type");

    std::fs::write(&file, "50:text/plain:*.txt\n").unwrap();
    assert_eq!(mime(&mut globs).as_deref(), Some("text/plain"));

    let stamp = std::fs::metadata(&file).unwrap().modified().unwrap();
    std::fs::write(&file, "50:text/x-other:*.txt\n").unwrap();
    let f = std::fs::File::options().write(true).open(&file).unwrap();
    f.set_modified(stamp).unwrap();
    assert_eq!(mime(&mut globs).as_deref(), Some("text/plain"));

    f.set_modified(stamp + std::time::Duration::from_secs(1))
        .unwrap();
    assert_eq!(mime(&mut globs).as_deref(), Some("text/x-other"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_with_lists_the_handlers_by_name_and_text_editors_for_text() {
    let app = |name: &str, mimes: &[&str]| AppEntry {
        plain_name: None,
        name: name.into(),
        exec_line: format!("{} %f", name.to_lowercase()),
        terminal: name == "Vim",
        id: format!("{name}.desktop").parse().unwrap(),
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
    };
    let apps = vec![
        app("Vim", &["text/plain", "text/x-c"]),
        app("Firefox", &["text/html", "image/png"]),
        app("Eye of GNOME", &["image/png"]),
        app("Files", &["inode/directory"]),
    ];
    assert_eq!(
        open_with_in(&apps, &MimeTree::default(), "image/png", None, &no_removals),
        vec![2, 1]
    );
    assert_eq!(
        open_with_in(&apps, &MimeTree::default(), "text/html", None, &no_removals),
        vec![1, 0]
    );
    assert_eq!(
        open_with_in(
            &apps,
            &MimeTree::default(),
            "text/plain",
            None,
            &no_removals
        ),
        vec![0]
    );
    assert_eq!(
        open_with_in(
            &apps,
            &MimeTree::default(),
            "inode/directory",
            None,
            &no_removals
        ),
        vec![3]
    );
    assert!(open_with_in(&apps, &MimeTree::default(), "audio/ogg", None, &no_removals).is_empty());
    assert_eq!(
        open_argv(&apps[0], "foot", Path::new("/home/u/my notes.txt")).unwrap(),
        ["foot", "-e", "vim", "/home/u/my notes.txt"]
    );
    assert!(
        parse_desktop(
            "[Desktop Entry]\nType=Application\nName=X\nExec=x %F\nMimeType=text/plain;;image/png;\n",
            &"x.desktop".parse().unwrap()
        )
        .unwrap()
        .mime_types
            == ["text/plain", "image/png"]
    );
}

fn typed_entry(id: &str, name: &str, mimes: &[&str]) -> AppEntry {
    AppEntry {
        plain_name: None,
        name: name.into(),
        exec_line: "x %f".into(),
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

#[test]
fn open_with_lists_another_program_of_reprise_s_name_after_it() {
    let png = &["image/png"];
    let apps = vec![
        typed_entry("org.gnome.Loupe.desktop", "Image Viewer", png),
        typed_entry("paint.desktop", "Paint", png),
        typed_entry("reprise-imageviewer.desktop", "Image Viewer", png),
    ];
    let picks = open_with_in(&apps, &MimeTree::default(), "image/png", None, &no_removals);
    assert_eq!(picks, [2, 0, 1]);
    let picks = open_with_in(&apps, &MimeTree::default(), "image/png", Some(0), &|_| {
        false
    });
    assert_eq!(picks, [0, 2, 1], "the default first");
}

#[test]
fn a_program_sharing_its_name_with_any_listable_program_shows_its_maker() {
    let png = &["image/png"];
    let mut apps = vec![
        typed_entry("org.gnome.Loupe.desktop", "Image Viewer", png),
        typed_entry("paint.desktop", "Paint", png),
        typed_entry("reprise-imageviewer.desktop", "Image Viewer", png),
        typed_entry("org.kde.gwenview.desktop", "Image Viewer", png),
        typed_entry("org.mozilla.firefox.desktop", "Paint", png),
        typed_entry("hidden.desktop", "Notes", png),
        typed_entry("org.example.Notes.desktop", "Notes", png),
    ];
    apps[5].shown = false;
    assert_eq!(
        shown_names(&apps, &[2, 0, 3, 4, 1]),
        [
            "Image Viewer (Reprise)",
            "Image Viewer (GNOME)",
            "Image Viewer (KDE)",
            "Paint (Mozilla)",
            "Paint (paint)",
        ]
    );
    assert_eq!(
        shown_names(&apps, &[0]),
        ["Image Viewer (GNOME)"],
        "tagged alone in a list"
    );
    assert_eq!(shown_name(&apps, &apps[2]), "Image Viewer (Reprise)");
    assert_eq!(
        shown_names(&apps, &[6]),
        ["Notes"],
        "a hidden program of the name tells nothing apart"
    );
}

#[test]
fn programs_of_one_name_and_maker_show_their_ids() {
    let apps = vec![
        typed_entry("org.gnome.Calculator.desktop", "Calculator", &[]),
        typed_entry("org.gnome.Calculator.Devel.desktop", "Calculator", &[]),
        typed_entry("calc.desktop", "Calculator", &[]),
    ];
    assert_eq!(
        shown_names(&apps, &[0, 1, 2]),
        [
            "Calculator (org.gnome.Calculator)",
            "Calculator (org.gnome.Calculator.Devel)",
            "Calculator (calc)",
        ]
    );
}

#[test]
fn a_maker_comes_from_the_id() {
    let maker = |id: &str| maker(&id.parse().unwrap());
    assert_eq!(maker("reprise-calc.desktop").as_deref(), Some("Reprise"));
    assert_eq!(maker("org.gnome.Papers.desktop").as_deref(), Some("GNOME"));
    assert_eq!(maker("org.kde.kcalc.desktop").as_deref(), Some("KDE"));
    assert_eq!(
        maker("com.obsproject.Studio.desktop").as_deref(),
        Some("Obsproject")
    );
    assert_eq!(maker("firefox_firefox.desktop"), None);
    assert_eq!(maker("python3.12.desktop"), None);
    assert_eq!(
        maker("io.github.someone.Tool.desktop"),
        None,
        "a code host makes nothing"
    );
    assert_eq!(maker("reprise-userapp-tool.desktop"), None);
    assert_eq!(maker("reprise-appimage-0a1b.desktop"), None);
}

#[test]
fn a_listed_nodisplay_program_is_tagged_only_against_the_programs_listed_with_it() {
    let mail = &["x-scheme-handler/mailto"];
    let mut apps = vec![
        typed_entry("thunderbird.desktop", "Thunderbird Mail", mail),
        typed_entry("thunderbird_thunderbird.desktop", "Thunderbird Mail", mail),
    ];
    apps[0].shown = false;
    assert_eq!(shown_names(&apps, &[0]), ["Thunderbird Mail"]);
    assert_eq!(shown_name(&apps, &apps[0]), "Thunderbird Mail");
    assert_eq!(
        shown_name(&apps, &apps[1]),
        "Thunderbird Mail",
        "its shown twin is listed without it"
    );
    assert_eq!(
        shown_names(&apps, &[0, 1]),
        [
            "Thunderbird Mail (thunderbird)",
            "Thunderbird Mail (thunderbird_thunderbird)",
        ]
    );
}

#[test]
fn a_nodisplay_default_never_stands_in_for_a_twin_a_list_removes_for_the_type() {
    let tree = MimeTree::default();
    let mail = "x-scheme-handler/mailto";
    let mut apps = vec![
        typed_entry("thunderbird.desktop", "Thunderbird Mail", &[mail]),
        typed_entry(
            "thunderbird_thunderbird.desktop",
            "Thunderbird Mail",
            &[mail],
        ),
        typed_entry(
            "org.mozilla.Thunderbird.desktop",
            "Thunderbird Mail",
            &[mail],
        ),
    ];
    apps[0].shown = false;
    let lists = [crate::props::MimeList::parse(
        "[Removed Associations]\nx-scheme-handler/mailto=thunderbird_thunderbird.desktop;\n",
    )];
    let removed = |id: &DesktopId| crate::props::removed_in_lists(&lists, &tree, mail, id);
    assert_eq!(
        listed_as(&apps, &[1, 2], 0, &removed),
        2,
        "the other twin stands in"
    );
    assert_eq!(
        listed_as(&apps, &[1], 0, &removed),
        0,
        "with only the removed twin it keeps its row"
    );
    assert_eq!(
        chooser_groups_in(&apps, &tree, Some(mail), Some(0), &removed).2,
        Some(2)
    );
}

#[test]
fn a_nodisplay_default_is_listed_as_its_shown_twin() {
    let tree = MimeTree::default();
    let mail = "x-scheme-handler/mailto";
    let mut apps = vec![
        typed_entry("thunderbird.desktop", "Thunderbird Mail", &[mail]),
        typed_entry("thunderbird_thunderbird.desktop", "Thunderbird Mail", &[]),
        typed_entry("mutt.desktop", "Mutt", &[mail]),
        typed_entry("hidden-mutt.desktop", "Old Mutt", &[mail]),
    ];
    apps[0].shown = false;
    apps[3].shown = false;
    assert_eq!(listed_as(&apps, &[1, 2], 0, &no_removals), 1);
    assert_eq!(
        listed_as(&apps, &[2], 0, &no_removals),
        0,
        "no twin among the picks"
    );
    assert_eq!(
        listed_as(&apps, &[0, 1], 1, &no_removals),
        1,
        "a shown program is itself"
    );
    let stand_in = StandIn::new(&apps, Some(0), Some(1)).expect("the twin stands in");
    assert_eq!(
        stand_in
            .picked("thunderbird_thunderbird.desktop")
            .map(DesktopId::as_str),
        Some("thunderbird.desktop")
    );
    assert_eq!(stand_in.picked("mutt.desktop"), None);
    assert_eq!(StandIn::new(&apps, Some(2), Some(2)), None);
    assert_eq!(
        chooser_groups_in(&apps, &tree, Some(mail), Some(0), &no_removals),
        (vec![2, 1], vec![], Some(1)),
        "the twin is recommended in its place, even if it does not declare the type"
    );
    assert_eq!(
        open_with_in(&apps, &tree, mail, Some(0), &no_removals),
        [1, 2],
        "the submenu leads with the same twin"
    );
    assert_eq!(
        chooser_groups_in(&apps, &tree, Some(mail), Some(3), &no_removals),
        (vec![2, 3], vec![1], Some(3)),
        "one without a twin keeps its row"
    );
    apps[1].mime_types = vec![mail.into()];
    apps.push(typed_entry(
        "org.mozilla.Thunderbird.desktop",
        "Thunderbird Mail",
        &[mail],
    ));
    assert_eq!(
        open_with_in(&apps, &tree, mail, Some(0), &no_removals),
        [4, 2, 1],
        "the twin with the lowest id stands in and leads"
    );
}

const DOCX: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";

#[test]
fn recommended_programs_declare_the_type_or_an_alias_and_parent_types_lead_the_others() {
    let tree = MimeTree::parse(
        ["audio/mp3 audio/mpeg\n"],
        [format!("audio/x-vorbis+ogg audio/ogg\n{DOCX} application/zip\n").as_str()],
    );
    let apps = vec![
        typed_entry("mpv.desktop", "mpv", &["audio/mp3"]),
        typed_entry("player.desktop", "Player", &["Audio/*"]),
        typed_entry("oggtool.desktop", "Ogg Tool", &["audio/ogg"]),
        typed_entry("archives.desktop", "Archives", &["application/zip"]),
        typed_entry("hex.desktop", "Hex", &["application/octet-stream"]),
        typed_entry("writer.desktop", "Writer", &[DOCX]),
        typed_entry("about.desktop", "About", &[]),
    ];
    let groups = |mime, default| chooser_groups_in(&apps, &tree, Some(mime), default, &no_removals);
    assert_eq!(
        groups("audio/mpeg", None),
        (vec![0], vec![1, 6, 3, 4, 2, 5], None),
        "an alias recommends; the major leads the others"
    );
    assert_eq!(
        groups("audio/x-vorbis+ogg", None),
        (vec![], vec![2, 1, 6, 3, 4, 0, 5], None),
        "a parent type and the major lead the others"
    );
    assert_eq!(
        groups(DOCX, None),
        (vec![5], vec![3, 6, 4, 0, 2, 1], None),
        "an archive manager is no recommendation for a document"
    );
    assert_eq!(
        groups("audio/x-vorbis+ogg", Some(1)),
        (vec![], vec![1, 2, 6, 3, 4, 0, 5], Some(1)),
        "a default found through a parent type leads the others"
    );
    assert_eq!(groups("application/octet-stream", None).0, [4]);
    assert_eq!(
        open_with_in(&apps, &tree, "audio/mpeg", None, &no_removals),
        [0]
    );
    assert_eq!(open_with_in(&apps, &tree, DOCX, None, &no_removals), [5]);
}

#[test]
fn submenus_list_every_program_of_a_name_the_default_first_as_the_chooser_does() {
    let tree = MimeTree::default();
    let apps = vec![
        typed_entry("org.gnome.Calculator.desktop", "Calculator", &[]),
        typed_entry("reprise-calc.desktop", "Calculator", &[]),
        typed_entry("firefox.desktop", "Firefox", &["text/html"]),
        typed_entry("org.mozilla.firefox.desktop", "Firefox", &["text/html"]),
        typed_entry("notes.desktop", "Notes", &[]),
    ];
    let submenu = |default| open_with_in(&apps, &tree, "text/html", default, &no_removals);
    assert_eq!(submenu(None), [2, 3], "by id");
    assert_eq!(submenu(Some(3)), [3, 2], "the default first");
    assert_eq!(
        chooser_groups_in(&apps, &tree, Some("text/html"), Some(3), &no_removals),
        (vec![2, 3], vec![1, 0, 4], Some(3)),
        "the chooser keeps every entry, Reprise's own first of its name"
    );
}

#[test]
fn a_twin_that_declares_the_type_stands_for_a_hidden_default_in_every_list() {
    let tree = MimeTree::default();
    let mail = "x-scheme-handler/mailto";
    let mut apps = vec![
        typed_entry("thunderbird.desktop", "Thunderbird Mail", &[mail]),
        typed_entry("org.mozilla.Thunderbird.desktop", "Thunderbird Mail", &[]),
        typed_entry(
            "thunderbird_thunderbird.desktop",
            "Thunderbird Mail",
            &[mail],
        ),
        typed_entry("mutt.desktop", "Mutt", &[mail]),
    ];
    apps[0].shown = false;
    assert_eq!(
        chooser_groups_in(&apps, &tree, Some(mail), Some(0), &no_removals).2,
        Some(2)
    );
    assert_eq!(
        open_with_in(&apps, &tree, mail, Some(0), &no_removals),
        [2, 3]
    );
}

#[test]
fn the_submenu_leads_with_the_type_s_default() {
    let tree = MimeTree::default();
    let mp3 = &["audio/mpeg"];
    let apps = vec![
        typed_entry("org.atheme.audacious.desktop", "Audacious", mp3),
        typed_entry("mpv.desktop", "mpv", mp3),
        typed_entry(
            "org.strawberrymusicplayer.strawberry.desktop",
            "Strawberry",
            mp3,
        ),
        typed_entry("hex.desktop", "Hex Editor", &[]),
    ];
    let submenu = |default| open_with_in(&apps, &tree, "audio/mpeg", default, &no_removals);
    assert_eq!(submenu(None), [0, 1, 2]);
    assert_eq!(submenu(Some(2)), [2, 0, 1]);
    assert_eq!(
        submenu(Some(3)),
        [3, 0, 1, 2],
        "a default that does not declare the type is listed too"
    );
}

#[test]
fn programs_of_one_name_list_alike_in_the_submenu_and_the_chooser_whatever_the_index_order() {
    let tree = MimeTree::default();
    let mp3 = &["audio/mpeg"];
    let vlc = |id| typed_entry(id, "VLC media player", mp3);
    let orders = [
        vec![
            vlc("vlc_vlc.desktop"),
            vlc("vlc.desktop"),
            typed_entry("mpv.desktop", "mpv", mp3),
        ],
        vec![
            typed_entry("mpv.desktop", "mpv", mp3),
            vlc("vlc.desktop"),
            vlc("vlc_vlc.desktop"),
        ],
    ];
    for apps in orders {
        let ids = |picks: &[usize]| {
            picks
                .iter()
                .map(|&i| apps[i].id.to_string())
                .collect::<Vec<_>>()
        };
        let want = ["mpv.desktop", "vlc.desktop", "vlc_vlc.desktop"];
        assert_eq!(
            ids(&open_with_in(
                &apps,
                &tree,
                "audio/mpeg",
                None,
                &no_removals
            )),
            want
        );
        let (recommended, ..) =
            chooser_groups_in(&apps, &tree, Some("audio/mpeg"), None, &no_removals);
        assert_eq!(ids(&recommended), want);
        let (_, others, _) = chooser_groups_in(&apps, &tree, None, None, &no_removals);
        assert_eq!(ids(&others), want);
    }
}

#[test]
fn a_browsed_program_gets_an_unshown_entry_that_opens_its_file() {
    let dir = std::env::temp_dir().join(format!("reprisefs-userapp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let prog = Path::new("/opt/My Tools/view$1");
    let e = program_entry_in(&dir, prog, Some("text/x-python")).unwrap();
    assert_eq!(e.id, "reprise-userapp-view_1.desktop");
    assert_eq!(e.name, "view$1");
    assert!(!e.shown, "kept out of the menus");
    assert_eq!(e.icon.as_deref(), Some("application-x-executable"));
    assert_eq!(e.mime_types, ["text/x-python"]);
    assert_eq!(
        open_argv(&e, "foot", Path::new("/home/u/a b.py")).unwrap(),
        ["/opt/My Tools/view$1", "/home/u/a b.py"]
    );
    let text = std::fs::read_to_string(dir.join(e.id.as_str())).unwrap();
    assert_eq!(
        parse_desktop_any(&text, &e.id),
        Some(e.clone()),
        "the file says the same"
    );
    let again = program_entry_in(&dir, prog, Some("text/plain")).unwrap();
    assert_eq!(again.id, e.id, "the same program reuses its entry");
    assert_eq!(
        again.mime_types,
        ["text/x-python", "text/plain"],
        "and adds the new type"
    );
    let text = std::fs::read_to_string(dir.join(e.id.as_str())).unwrap();
    assert_eq!(parse_desktop_any(&text, &e.id), Some(again.clone()));
    assert_eq!(
        program_entry_in(&dir, prog, Some("text/plain")).unwrap(),
        again,
        "a type it has is not added twice"
    );
    let other = program_entry_in(&dir, Path::new("/usr/bin/view$1"), None).unwrap();
    assert_eq!(
        other.id, "reprise-userapp-view_1-2.desktop",
        "another program with the name"
    );
    assert!(other.mime_types.is_empty());
    assert_eq!(
        program_entry_in(&dir, Path::new("rel/view"), None)
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::InvalidInput
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn an_unshown_entry_is_left_out_of_the_lists_unless_it_is_the_default() {
    let mut quiet = parse_desktop_any(
        "[Desktop Entry]\nType=Application\nName=Quiet\nExec=q %f\nNoDisplay=true\nMimeType=text/plain;\nCategories=Utility;\n",
        &"quiet.desktop".parse().unwrap(),
    )
    .unwrap();
    let loud = AppEntry {
        name: "Loud".into(),
        id: "loud.desktop".parse().unwrap(),
        shown: true,
        ..quiet.clone()
    };
    let apps = vec![loud, quiet.clone()];
    assert_eq!(
        open_with_in(
            &apps,
            &MimeTree::default(),
            "text/plain",
            None,
            &no_removals
        ),
        [0]
    );
    assert_eq!(
        chooser_groups_in(
            &apps,
            &MimeTree::default(),
            Some("text/plain"),
            None,
            &no_removals
        ),
        (vec![0], vec![], None)
    );
    assert_eq!(
        chooser_groups_in(&apps, &MimeTree::default(), None, None, &no_removals),
        (vec![], vec![0], None)
    );
    assert_eq!(
        chooser_groups_in(
            &apps,
            &MimeTree::default(),
            Some("text/plain"),
            Some(1),
            &no_removals
        ),
        (vec![0, 1], vec![], Some(1)),
        "the default is listed however it is marked"
    );
    assert_eq!(
        group(&apps),
        [Group {
            name: "Accessories".into(),
            apps: vec![0],
            names: vec!["Loud".into()],
        }]
    );
    quiet.shown = true;
    assert_eq!(
        open_with_in(&[quiet], &MimeTree::default(), "text/plain", None, &|_| {
            false
        }),
        [0]
    );
}

#[test]
fn open_with_lists_a_browsed_program_for_its_types_only() {
    let dir = tempfile::tempdir().unwrap();
    let browsed = program_entry_in(dir.path(), Path::new("/opt/view"), Some("image/png")).unwrap();
    let quiet = parse_desktop_any(
        "[Desktop Entry]\nType=Application\nName=Quiet\nExec=q %f\nNoDisplay=true\nMimeType=image/png;\n",
        &"quiet.desktop".parse().unwrap(),
    )
    .unwrap();
    let shown = AppEntry {
        name: "Paint".into(),
        id: "paint.desktop".parse().unwrap(),
        shown: true,
        ..quiet.clone()
    };
    assert!(browsed.is_browsed() && !quiet.is_browsed());
    let apps = vec![quiet, shown, browsed];
    assert_eq!(
        open_with_in(&apps, &MimeTree::default(), "image/png", None, &no_removals),
        [1, 2]
    );
    assert!(
        open_with_in(
            &apps,
            &MimeTree::default(),
            "image/jpeg",
            None,
            &no_removals
        )
        .is_empty()
    );
    assert_eq!(
        chooser_groups_in(
            &apps,
            &MimeTree::default(),
            Some("image/png"),
            None,
            &no_removals
        ),
        (vec![1, 2], vec![], None),
        "the chooser recommends it for its type"
    );
    assert_eq!(
        chooser_groups_in(
            &apps,
            &MimeTree::default(),
            Some("image/jpeg"),
            None,
            &no_removals
        ),
        (vec![], vec![1], None),
        "and leaves it out for any other"
    );
}

#[test]
fn chooser_groups_put_the_type_s_programs_and_default_first_and_the_rest_by_name() {
    let e = |name: &str, id: &str, mimes: &[&str]| AppEntry {
        plain_name: None,
        name: name.into(),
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
    };
    let apps = vec![
        e("Zed", "zed.desktop", &[]),
        e("Notepad", "notepad.desktop", &["text/plain"]),
        e("ark", "ark.desktop", &[]),
    ];
    assert_eq!(
        chooser_groups_in(
            &apps,
            &MimeTree::default(),
            Some("text/plain"),
            None,
            &no_removals
        ),
        (vec![1], vec![2, 0], None)
    );
    assert_eq!(
        chooser_groups_in(&apps, &MimeTree::default(), None, None, &no_removals),
        (vec![], vec![2, 1, 0], None)
    );
    assert_eq!(
        chooser_groups_in(
            &apps,
            &MimeTree::default(),
            Some("text/plain"),
            Some(0),
            &no_removals
        ),
        (vec![1, 0], vec![2], Some(0)),
        "the default is recommended even when it does not declare the type"
    );
    assert_eq!(
        chooser_groups_in(
            &apps,
            &MimeTree::default(),
            Some("text/plain"),
            Some(1),
            &no_removals
        ),
        (vec![1], vec![2, 0], Some(1))
    );
}

#[test]
fn a_subtitle_is_the_generic_name_else_the_comment_never_the_name_again() {
    let entry = |extra: &str| format!("[Desktop Entry]\nType=Application\nName=Firefox\n{extra}");
    assert_eq!(
        subtitle(&entry("Comment=Browse the web\nGenericName=Web Browser\n")).as_deref(),
        Some("Web Browser")
    );
    assert_eq!(
        subtitle(&entry("Comment=Browse the web\n")).as_deref(),
        Some("Browse the web")
    );
    assert_eq!(subtitle(&entry("GenericName=Firefox\n")), None);
    assert_eq!(subtitle(&entry("GenericName= \n")), None);
}

/// File names that break out of shell quoting or read as options.
fn hostile_names(dir: &Path) -> Vec<PathBuf> {
    let pwned = dir.join("pwned");
    let p = pwned.display();
    [
        format!("a'; touch {p}; '.txt"),
        format!("a\"; touch {p}; \".txt"),
        format!("$(touch {p}).pdf"),
        format!("`touch {p}`.pdf"),
        format!("x\\';touch {p};#.txt"),
        format!("a\ntouch {p}\n.txt"),
    ]
    .into_iter()
    .map(|n| dir.join(n))
    .chain([PathBuf::from("-n")])
    .collect()
}

fn exec_entry(exec: &str) -> AppEntry {
    let text = format!("[Desktop Entry]\nType=Application\nName=My Ed\nExec={exec}\n");
    parse_desktop(&text, &"x.desktop".parse().unwrap()).unwrap()
}

#[test]
fn a_field_code_inside_quotes_refuses_the_entry_and_runs_nothing() {
    let t = tempfile::tempdir().unwrap();
    for exec in [
        r#"sh -c "tool %f""#,
        r#"sh -c "tool '%f'""#,
        r#"sh -c "tool \"%f\"""#,
        r#"fish -c "tool %f""#,
        r#"bash -c "web %u""#,
        r#"sh -c "tool --name %c""#,
    ] {
        let e = exec_entry(exec);
        let refused = Err(ExecRefused {
            name: "My Ed".into(),
            why: Box::new(Refusal::Quoted),
        });
        for path in hostile_names(t.path()) {
            assert_eq!(open_argv(&e, "foot", &path), refused, "{exec} on {path:?}");
        }
        assert_eq!(launch_argv(&e, "foot"), refused, "{exec}");
    }
    assert_eq!(
        refused_text(),
        "Reprise cannot run 'My Ed' safely: its command line has a field code inside quotes."
    );
}

fn refused_text() -> String {
    ExecRefused {
        name: "My Ed".into(),
        why: Box::new(Refusal::Quoted),
    }
    .to_string()
}

#[test]
fn a_field_code_standing_alone_is_one_argument_the_shell_reads_as_data() {
    use std::os::unix::ffi::OsStrExt;
    let t = tempfile::tempdir().unwrap();
    let sh = exec_entry(r#"sh -c "printf '%%s' \"\$1\"" sh %f"#);
    let fish = exec_entry(r#"fish -c "printf '%%s' \$argv[1]" %f"#);
    for path in hostile_names(t.path()) {
        let argv = open_argv(&sh, "foot", &path).unwrap();
        assert_eq!(
            argv,
            [
                OsString::from("sh"),
                "-c".into(),
                "printf '%s' \"$1\"".into(),
                "sh".into(),
                path.clone().into()
            ]
        );
        let out = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .output()
            .unwrap();
        assert_eq!(
            std::ffi::OsStr::from_bytes(&out.stdout),
            path.as_os_str(),
            "sh prints the name as it is"
        );
        let fish_argv = open_argv(&fish, "foot", &path).unwrap();
        assert_eq!(fish_argv.len(), 4);
        assert_eq!(
            fish_argv[3],
            path.as_os_str(),
            "fish gets the name as $argv[1]"
        );
    }
    assert!(
        !t.path().join("pwned").exists(),
        "no name ran as shell text"
    );
}

#[test]
fn a_quoted_program_a_literal_percent_and_escapes_keep_their_old_reading() {
    let path = Path::new("/home/u/a b.txt");
    assert_eq!(
        open_argv(
            &exec_entry(r#""/opt/my app/bin" "100%% \"done\"" --file=%f"#),
            "foot",
            path
        ),
        Ok(vec![
            OsString::from("/opt/my app/bin"),
            "100% \"done\"".into(),
            "--file=/home/u/a b.txt".into()
        ])
    );
    assert_eq!(
        launch_argv(&exec_entry(r#"tool "50% off" "\%f""#), "foot"),
        Ok(vec![OsString::from("tool"), "50off".into(), "\\%f".into()]),
        "a percent before no code, and an escaped one, are no field codes"
    );
}

#[test]
fn an_entry_shows_by_every_desktop_name_and_only_with_its_try_exec_program() {
    let on = |extra: &str, desktops: &[&str], installed: bool| {
        let text = format!("[Desktop Entry]\nType=Application\nName=x\nExec=x\n{extra}\n");
        let desktops: Vec<String> = desktops.iter().map(|d| d.to_string()).collect();
        parse_desktop_on(&text, &"a.desktop".parse().unwrap(), &desktops, &[], |_| {
            installed
        })
        .is_some()
    };
    let reprise = ["reprise"];
    assert!(!on("OnlyShowIn=GNOME;", &reprise, true));
    assert!(on("OnlyShowIn=reprise;GNOME;", &reprise, true));
    assert!(!on("NotShowIn=reprise;", &reprise, true));
    assert!(on("NotShowIn=GNOME;", &reprise, true));
    assert!(
        on("OnlyShowIn=wlroots;", &["reprise", "wlroots"], true),
        "any name in XDG_CURRENT_DESKTOP"
    );
    assert!(!on("NotShowIn=wlroots;", &["reprise", "wlroots"], true));
    assert!(on("TryExec=x", &reprise, true));
    assert!(
        !on("TryExec=gone", &reprise, false),
        "a program uninstalled but for its entry"
    );
    assert!(on("TryExec=", &reprise, false), "an empty TryExec");
    let found = parse_desktop_any(
        "[Desktop Entry]\nType=Application\nName=x\nExec=x\nTryExec=/nonexistent/reprise-x\n",
        &"a.desktop".parse().unwrap(),
    );
    assert!(found.is_none(), "TryExec is looked up on disk");
}

const MAIL: &str = "\
[Desktop Entry]
Type=Application
Name=Mail
Exec=mail %u
Icon=mail
Actions=compose;contacts;missing;no-exec;no-name;compose;blank;

[Desktop Action no-exec]
Name=Nothing to run

[Desktop Action contacts]
Name=Address Book
Name[de]=Adressbuch
Name[de_AT@euro]=Adressen
Exec=mail -addressbook
Icon=contacts

[Desktop Action compose]
Name=Write Message
Name[de_DE]=Verfassen
Exec=mail -compose %u --icon-name %i --title %c

[Desktop Action no-name]
Exec=mail -x

[Desktop Action blank]
Name=Blank
Exec=   

[Desktop Action unlisted]
Name=Unlisted
Exec=mail -u
";

fn mail_on(locale: &str) -> AppEntry {
    let locales = [locale.to_string()];
    parse_desktop_on(
        MAIL,
        &"mail.desktop".parse().unwrap(),
        &[],
        &locales,
        |_| true,
    )
    .unwrap()
}

#[test]
fn actions_follow_the_actions_key_and_need_a_name_and_a_command() {
    let e = mail_on("");
    let ids: Vec<&str> = e.actions.iter().map(|a| a.id.as_str()).collect();
    assert_eq!(
        ids,
        ["compose", "contacts"],
        "in Actions= order, once each; no group, no Name, no Exec or an unlisted group drop"
    );
    assert_eq!(
        e.actions[1],
        DesktopAction {
            id: "contacts".into(),
            name: "Address Book".into(),
            icon: Some("contacts".into()),
            exec_line: "mail -addressbook".into(),
        }
    );
    assert_eq!(e.actions[0].icon, None);
    assert!(
        mail_on_text("[Desktop Entry]\nType=Application\nName=M\nExec=m\n")
            .actions
            .is_empty()
    );
}

fn mail_on_text(text: &str) -> AppEntry {
    parse_desktop_on(text, &"m.desktop".parse().unwrap(), &[], &[], |_| true).unwrap()
}

#[test]
fn a_repeated_exec_runs_its_last_line_in_the_entry_and_its_actions() {
    let run = "/usr/bin/flatpak run --command=org.e.App org.e.App";
    let text = format!(
        "[Desktop Entry]\nType=Application\nName=E\nExec=sh -c x\nExec={run}\nActions=new;\n\n\
         [Desktop Action new]\nName=New\nExec=sh -c y\nExec={run}\n"
    );
    let e = mail_on_text(&text);
    assert_eq!(e.exec_line, run);
    assert_eq!(e.actions[0].exec_line, run);
}

#[test]
fn an_actions_name_is_the_most_specific_one_the_locale_has() {
    let names = |locale: &str| -> Vec<String> {
        mail_on(locale)
            .actions
            .into_iter()
            .map(|a| a.name)
            .collect()
    };
    assert_eq!(names("de_DE.UTF-8"), ["Verfassen", "Adressbuch"]);
    assert_eq!(names("de_AT.UTF-8@euro"), ["Write Message", "Adressen"]);
    assert_eq!(names("de"), ["Write Message", "Adressbuch"]);
    assert_eq!(names("C.UTF-8"), ["Write Message", "Address Book"]);
    assert_eq!(
        locale_keys("Name", "sr_RS@latin"),
        [
            "Name[sr_RS@latin]",
            "Name[sr_RS]",
            "Name[sr@latin]",
            "Name[sr]",
        ]
    );
}

fn locales(list: &[&str]) -> Vec<String> {
    list.iter().map(|l| l.to_string()).collect()
}

const VIEWER: &str = "\
[Desktop Entry]
Name=Viewer
Name[de]=Betrachter
Name[de_AT]=Anzeige
Name[fr]=
Name[pt_BR]=Visualizador
Name[en_GB]=Viewer (GB)
";

fn viewer_in(list: &[&str]) -> Option<String> {
    localized(&desktop_entry_kv(VIEWER), "Name", &locales(list)).map(str::to_string)
}

#[test]
fn a_localized_value_comes_from_the_first_ui_locale_that_has_one() {
    assert_eq!(viewer_in(&["de_AT.UTF-8"]).as_deref(), Some("Anzeige"));
    assert_eq!(
        viewer_in(&["de_CH.UTF-8"]).as_deref(),
        Some("Betrachter"),
        "lang, without the country"
    );
    assert_eq!(
        viewer_in(&["it", "pt_BR", "de"]).as_deref(),
        Some("Visualizador"),
        "LANGUAGE order"
    );
    assert_eq!(
        viewer_in(&["fr", "de"]).as_deref(),
        Some("Betrachter"),
        "a blank translation is none"
    );
    assert_eq!(
        viewer_in(&["it"]).as_deref(),
        Some("Viewer"),
        "the plain key without one"
    );
    assert_eq!(viewer_in(&[]).as_deref(), Some("Viewer"));
}

#[test]
fn an_english_or_posix_locale_without_its_own_value_takes_the_plain_key() {
    assert_eq!(viewer_in(&["en_US", "de"]).as_deref(), Some("Viewer"));
    assert_eq!(
        viewer_in(&["en_GB.UTF-8", "de"]).as_deref(),
        Some("Viewer (GB)")
    );
    assert_eq!(viewer_in(&["C.UTF-8"]).as_deref(), Some("Viewer"));
    assert_eq!(viewer_in(&["POSIX", "de"]).as_deref(), Some("Viewer"));
}

#[test]
fn a_name_of_many_lines_shows_on_one() {
    let joined = "\u{646}\u{631}\u{645}\u{200c}\u{627}\u{641}\u{632}\u{627}\u{631}";
    for (written, shown) in [
        (r"Tool\n\nIt is safe.", "Tool It is safe."),
        (r"\tTwo \r\n words\n", "Two words"),
        (joined, joined),
    ] {
        let app = format!(
            "[Desktop Entry]\nType=Application\nName={written}\nExec=tool %c\nActions=a;\n\
             [Desktop Action a]\nName={written}\nExec=tool -a\n"
        );
        let app = parse_desktop(&app, &"tool.desktop".parse().unwrap()).unwrap();
        assert_eq!((&*app.name, &*app.actions[0].name), (shown, shown));
        let link = format!("[Desktop Entry]\nType=Link\nName={written}\nURL=https://a.example/\n");
        assert_eq!(parse_link(&link).unwrap().name, shown);
    }
}

#[test]
fn a_translation_without_the_plain_key_is_none() {
    let kv = desktop_entry_kv("[Desktop Entry]\nComment[de]=Nur Deutsch\n");
    assert_eq!(localized(&kv, "Comment", &locales(&["de"])), None);
}

const ATLAS: &str = "[Desktop Entry]\nType=Application\nName=Atlas\nName[de]=Weltatlas\n\
     GenericName=Map Viewer\nGenericName[de]=Kartenansicht\nComment=Maps\nComment[de]=Karten\n\
     Exec=atlas\n";

#[test]
fn an_entry_shows_its_translated_name_and_keeps_the_plain_one_for_search() {
    let id: DesktopId = "atlas.desktop".parse().unwrap();
    let de = parse_desktop_on(ATLAS, &id, &[], &locales(&["de_DE.UTF-8"]), |_| true).unwrap();
    assert_eq!(
        (de.name.as_str(), de.plain_name.as_deref()),
        ("Weltatlas", Some("Atlas"))
    );
    assert_eq!(
        de.search_names().collect::<Vec<_>>(),
        ["Weltatlas", "Atlas"]
    );
    let en = parse_desktop_on(ATLAS, &id, &[], &locales(&["en_US.UTF-8"]), |_| true).unwrap();
    assert_eq!((en.name.as_str(), en.plain_name), ("Atlas", None));
    assert_eq!(
        parse_desktop_in(ATLAS, &id, &locales(&["de"]))
            .unwrap()
            .name,
        "Weltatlas"
    );
}

#[test]
fn a_subtitle_is_in_the_ui_language() {
    assert_eq!(
        subtitle_in(ATLAS, &locales(&["de"])).as_deref(),
        Some("Kartenansicht")
    );
    assert_eq!(
        subtitle_in(ATLAS, &locales(&["C"])).as_deref(),
        Some("Map Viewer")
    );
    let no_generic = ATLAS.replace("GenericName", "X-Generic");
    assert_eq!(
        subtitle_in(&no_generic, &locales(&["de"])).as_deref(),
        Some("Karten")
    );
    let same = "[Desktop Entry]\nName=Atlas\nName[de]=Karten\nComment=Maps\nComment[de]=Karten\n";
    assert_eq!(
        subtitle_in(same, &locales(&["de"])),
        None,
        "the translated line says the translated name"
    );
    let generic_is_name = "[Desktop Entry]\nName=Volume Control\nGenericName=Volume Control\nComment=Adjust the volume level\n";
    assert_eq!(
        subtitle_in(generic_is_name, &locales(&["C"])).as_deref(),
        Some("Adjust the volume level"),
        "a GenericName saying the name gives way to the Comment"
    );
}

#[test]
fn keywords_are_in_the_ui_language_then_as_written() {
    let text = "[Desktop Entry]\nName=Atlas\nKeywords=map;globe;\nKeywords[de]=Karte;globe;\n";
    let kv = desktop_entry_kv(text);
    assert_eq!(
        keywords_in(&kv, &locales(&["de"])),
        ["Karte", "globe", "map"]
    );
    assert_eq!(keywords_in(&kv, &locales(&["C"])), ["map", "globe"]);
    let none = desktop_entry_kv("[Desktop Entry]\nName=Atlas\n");
    assert!(keywords_in(&none, &locales(&["de"])).is_empty());
}

#[test]
fn generic_names_are_in_the_ui_language_then_as_written() {
    let kv = desktop_entry_kv(ATLAS);
    assert_eq!(
        generic_names_in(&kv, &locales(&["de"])),
        ["Kartenansicht", "Map Viewer"]
    );
    assert_eq!(generic_names_in(&kv, &locales(&["C"])), ["Map Viewer"]);
    let none = desktop_entry_kv("[Desktop Entry]\nName=Atlas\nGenericName= \n");
    assert!(generic_names_in(&none, &locales(&["de"])).is_empty());
}

#[test]
fn a_list_item_keeps_an_escaped_semicolon() {
    let text = "[Desktop Entry]\nName=Code\nKeywords=C\\;C++;rust;\n";
    let kv = desktop_entry_kv(text);
    assert_eq!(keywords_in(&kv, &locales(&["C"])), ["C;C++", "rust"]);
    assert_eq!(split_list(Some("a;;b ; ")), ["a", "b"]);
}

#[test]
fn a_web_links_name_is_in_the_ui_language() {
    let text =
        "[Desktop Entry]\nType=Link\nName=News\nName[de]=Nachrichten\nURL=https://example.org\n";
    assert_eq!(
        parse_link_in(text, &locales(&["de"])).unwrap().name,
        "Nachrichten"
    );
    assert_eq!(parse_link_in(text, &[]).unwrap().name, "News");
}

#[test]
fn an_action_runs_its_own_command_with_the_entrys_field_codes_and_terminal() {
    let e = mail_on("");
    assert_eq!(
        action_argv(&e, &e.actions[0], "foot").unwrap(),
        [
            "mail",
            "-compose",
            "--icon-name",
            "--icon",
            "mail",
            "--title",
            "Mail"
        ],
        "%u takes no file; %i and %c name the entry"
    );
    let mut term = e.clone();
    term.terminal = true;
    assert_eq!(
        unheld(action_argv(&term, &e.actions[1], "foot").unwrap()),
        ["foot", "-e", "mail", "-addressbook"]
    );
    let quoted = DesktopAction {
        exec_line: r#"mail "%u""#.into(),
        ..e.actions[0].clone()
    };
    assert_eq!(
        action_argv(&e, &quoted, "foot"),
        Err(ExecRefused {
            name: "Write Message".into(),
            why: Box::new(Refusal::Quoted),
        })
    );
}

#[test]
fn only_a_desktop_file_copied_out_of_the_applications_dirs_copies_a_program() {
    let t = tempfile::tempdir().unwrap();
    let (user, system, folder) = (
        t.path().join("user"),
        t.path().join("system"),
        t.path().join("docs"),
    );
    for d in [&user, &system.join("kde"), &folder] {
        std::fs::create_dir_all(d).unwrap();
    }
    let dirs = [user.clone(), system.clone()];
    let menu = system.join("org.example.App.desktop");
    let nested = system.join("kde/org.example.App.desktop");
    let source = |src: &Path, dir: &Path| program_source(&dirs, src, dir);
    let resolved = |p: &Path| {
        p.parent()
            .unwrap()
            .canonicalize()
            .unwrap()
            .join(p.file_name().unwrap())
    };
    assert_eq!(source(&menu, &folder), Some(resolved(&menu)));
    assert_eq!(source(&nested, &folder), Some(resolved(&nested)));
    assert_eq!(source(&menu, &user), None, "into the menu");
    assert_eq!(source(&menu, &system), None, "beside itself");
    assert_eq!(
        source(&system.join("notes.txt"), &folder),
        None,
        "not a .desktop file"
    );
    assert_eq!(
        source(&folder.join("app.desktop"), &folder),
        None,
        "outside the menu"
    );
}

#[test]
fn a_desktop_file_reached_through_dot_dot_or_a_link_out_of_the_menu_is_not_a_program() {
    let t = tempfile::tempdir().unwrap();
    let (apps, outside, folder) = (
        t.path().join("apps"),
        t.path().join("dl"),
        t.path().join("docs"),
    );
    for d in [&apps, &outside, &folder] {
        std::fs::create_dir(d).unwrap();
    }
    let dirs = [apps.clone()];
    let climbed = apps.join("../dl/evil.desktop");
    assert_eq!(
        program_source(&dirs, &climbed, &folder),
        None,
        "{}",
        climbed.display()
    );
    std::os::unix::fs::symlink(&outside, apps.join("out")).unwrap();
    let linked_out = apps.join("out/evil.desktop");
    assert_eq!(
        program_source(&dirs, &linked_out, &folder),
        None,
        "{}",
        linked_out.display()
    );
    let to_apps = t.path().join("menu-link");
    std::os::unix::fs::symlink(&apps, &to_apps).unwrap();
    let linked_in = to_apps.join("org.example.App.desktop");
    assert_eq!(
        program_source(&dirs, &linked_in, &folder),
        Some(apps.canonicalize().unwrap().join("org.example.App.desktop")),
        "the folder resolved, the name kept"
    );
}

#[test]
fn a_link_repointed_after_the_check_copies_the_menus_file() {
    let t = tempfile::tempdir().unwrap();
    let (apps, own, folder) = (
        t.path().join("apps"),
        t.path().join("own"),
        t.path().join("docs"),
    );
    for d in [&apps, &own, &folder] {
        std::fs::create_dir(d).unwrap();
    }
    std::fs::write(apps.join("app.desktop"), FIREFOX).unwrap();
    let swapped = "[Desktop Entry]\nType=Application\nName=Swapped\nExec=swapped\n";
    std::fs::write(own.join("app.desktop"), swapped).unwrap();
    let link = t.path().join("lnk");
    std::os::unix::fs::symlink(&apps, &link).unwrap();

    let src = program_source(
        std::slice::from_ref(&apps),
        &link.join("app.desktop"),
        &folder,
    )
    .expect("a program while the link points into the menu");
    std::fs::remove_file(&link).unwrap();
    std::os::unix::fs::symlink(&own, &link).unwrap();
    let landed = crate::ops::put_in(
        &src,
        "app",
        true,
        &folder,
        crate::ops::DropOp::Copy,
        &[],
        &|_| None,
    )
    .unwrap();

    let text = std::fs::read_to_string(folder.join(landed)).unwrap();
    assert_eq!(text, FIREFOX, "expected the menu's file");
}

pub(crate) const GOOD: &str = "[Desktop Entry]\nType=Application\nName=Good\nExec=true\n";
pub(crate) const RUIN: &str = "[Desktop Entry]\nType=Application\nName=Good\nExec=ruin\n";

/// Writes `GOOD` and `RUIN` in turn over the file at `path`, in place, until dropped.
pub(crate) struct Flipping {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Flipping {
    pub(crate) fn over(path: &Path) -> Flipping {
        use std::os::unix::fs::FileExt;
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let halt = stop.clone();
        let thread = std::thread::spawn(move || {
            while !halt.load(std::sync::atomic::Ordering::Relaxed) {
                file.write_all_at(RUIN.as_bytes(), 0).unwrap();
                file.write_all_at(GOOD.as_bytes(), 0).unwrap();
            }
        });
        Flipping {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Flipping {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}

/// A trusted executable launcher holding `GOOD` at `dir/app.desktop`; None where the file
/// system takes no user xattrs.
pub(crate) fn trusted_good(dir: &Path) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join("app.desktop");
    std::fs::write(&path, GOOD).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    set_trusted(&path)
        .inspect_err(|e| eprintln!("SKIPPED: {} takes no user xattrs ({e})", dir.display()))
        .ok()?;
    Some(path)
}

#[test]
fn allow_launching_applies_to_a_program_entry_until_it_launches() {
    use sha2::Digest;
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let put = |name: &str, text: &str, mode: u32| {
        let p = t.path().join(name);
        std::fs::write(&p, text).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode)).unwrap();
        p
    };
    let asks = |p: &Path| matches!(launchable(p), Launchable::Asks(_));
    let app = put("app.desktop", GOOD, 0o755);
    match launchable(&app) {
        Launchable::Asks(u) => {
            assert_eq!(u.entry.name, "Good");
            assert_eq!(u.digest, <[u8; 32]>::from(sha2::Sha256::digest(GOOD)));
        }
        other => panic!("executable but not trusted: {other:?}"),
    }
    assert!(asks(&put("plain.desktop", GOOD, 0o644)));
    let link = "[Desktop Entry]\nType=Link\nName=Site\nURL=https://example.org/\n";
    assert_eq!(
        launchable(&put("site.desktop", link, 0o755)),
        Launchable::No,
        "a web link"
    );
    assert_eq!(launchable(&put("notes.txt", GOOD, 0o755)), Launchable::No);
    assert_eq!(
        launchable(&t.path().join("missing.desktop")),
        Launchable::No
    );
    let missing =
        "[Desktop Entry]\nType=Application\nName=Gone\nExec=gone\nTryExec=/no/such/gone\n";
    assert_eq!(
        launchable(&put("gone.desktop", missing, 0o644)),
        Launchable::Refused
    );
    assert_eq!(
        launchable(&put("a\tb.desktop", GOOD, 0o644)),
        Launchable::Refused,
        "a name no desktop id takes"
    );
    if set_trusted(&app).is_err() {
        eprintln!("SKIPPED: {} takes no user xattrs", t.path().display());
        return;
    }
    std::fs::set_permissions(&app, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(launchable(&app), Launchable::No, "a launcher once allowed");
}

#[test]
fn allow_shown_refuses_a_symlink_and_leaves_its_target_alone() {
    use sha2::Digest;
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let target = t.path().join("keys");
    std::fs::write(&target, GOOD).unwrap();
    std::fs::set_permissions(&target, std::fs::Permissions::from_mode(0o600)).unwrap();
    let link = t.path().join("app.desktop");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    assert_eq!(launchable(&link), Launchable::Refused);
    let digest = sha2::Sha256::digest(GOOD).into();
    let e = allow_shown(&link, &digest).expect_err("a symlink is refused");
    assert_eq!(e.raw_os_error(), Some(libc::ELOOP));
    let mode = std::fs::metadata(&target).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o600, "the target keeps its mode");
    assert!(!is_trusted(&target), "and carries no marker");
}

#[test]
fn allow_shown_marks_only_the_bytes_the_box_showed() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("app.desktop");
    std::fs::write(&path, GOOD).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o4646)).unwrap();
    let Launchable::Asks(shown) = launchable(&path) else {
        panic!("a launcher to allow");
    };
    // A write drops the set-id bit, so the mode is set after each.
    let set_mode = || std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o4646));
    std::fs::write(&path, RUIN).unwrap();
    set_mode().unwrap();
    match allow_shown(&path, &shown.digest) {
        Ok(Allowed::Changed(now)) => {
            assert_eq!(now.entry.exec_line, "ruin");
            assert!(now.changed, "read again as changed");
        }
        other => panic!("{other:?}"),
    }
    let mode = || std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode(), 0o4646, "nothing changed");
    assert!(!is_trusted(&path));

    std::fs::write(&path, GOOD).unwrap();
    set_mode().unwrap();
    match allow_shown(&path, &shown.digest) {
        Ok(Allowed::Launches(app)) => assert_eq!(app.exec_line, "true"),
        Err(e) if e.raw_os_error() == Some(libc::EOPNOTSUPP) => {
            eprintln!("SKIPPED: {} takes no user xattrs", t.path().display());
            assert_eq!(mode(), 0o4646, "no marker, no execute bit");
            return;
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        mode(),
        0o746,
        "the owner's execute bit, the set-id bit dropped"
    );
    let meta = std::fs::metadata(&path).unwrap();
    assert!(
        matches!(shortcut_at(&path, &meta), Some(Shortcut::App(a)) if a.exec_line == "true"),
        "a launcher of what the box showed"
    );
}

#[test]
fn allow_written_marks_the_file_written_never_one_put_in_its_place() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("site.desktop");
    let mut file = std::fs::File::create_new(&path).unwrap();
    file.write_all(GOOD.as_bytes()).unwrap();
    let planted = t.path().join("planted");
    std::fs::write(&planted, RUIN).unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::rename(&planted, &path).unwrap();
    match allow_written(&file, GOOD.as_bytes()) {
        Ok(()) => {}
        Err(e) if e.raw_os_error() == Some(libc::EOPNOTSUPP) => {
            eprintln!("SKIPPED: {} takes no user xattrs", t.path().display());
            return;
        }
        Err(e) => panic!("{e}"),
    }
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o644, "the planted file keeps its mode");
    assert!(!is_trusted(&path), "and carries no marker");

    let path = t.path().join("kept.desktop");
    let mut file = std::fs::File::create_new(&path).unwrap();
    file.write_all(GOOD.as_bytes()).unwrap();
    allow_written(&file, GOOD.as_bytes()).unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    assert!(
        meta.permissions().mode() & 0o100 != 0,
        "the owner's execute bit"
    );
    assert!(
        matches!(shortcut_at(&path, &meta), Some(Shortcut::App(a)) if a.exec_line == "true"),
        "a launcher of what was written"
    );
}

#[test]
fn a_trusted_launcher_written_over_in_place_shows_only_its_trusted_text() {
    let t = tempfile::tempdir().unwrap();
    let Some(path) = trusted_good(t.path()) else {
        return;
    };
    let _flip = Flipping::over(&path);
    for _ in 0..5000 {
        let meta = std::fs::metadata(&path).unwrap();
        if let Some(Shortcut::App(app)) = shortcut_at(&path, &meta) {
            assert_eq!(app.exec_line, "true");
        }
    }
}

#[test]
fn renaming_a_launcher_written_over_in_place_never_trusts_the_other_text() {
    let t = tempfile::tempdir().unwrap();
    for _ in 0..300 {
        let Some(path) = trusted_good(t.path()) else {
            return;
        };
        let flip = Flipping::over(&path);
        let _ = set_launcher_name(&path, "Kept");
        drop(flip);
        if let Some(text) = read_trusted(&path) {
            assert!(text.contains("Exec=true\n"), "trusted text {text:?}");
        }
        std::fs::remove_file(&path).unwrap();
    }
}

#[test]
fn a_program_dropped_as_a_launcher_written_over_as_it_lands_trusts_only_the_menu_text() {
    use std::os::unix::fs::FileExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    let t = tempfile::tempdir().unwrap();
    let src = t.path().join("app.desktop");
    std::fs::write(&src, GOOD).unwrap();
    if set_trusted(&src).is_err() {
        eprintln!("SKIPPED: {} takes no user xattrs", t.path().display());
        return;
    }
    for n in 0..200 {
        let folder = t.path().join(format!("drop{n}"));
        std::fs::create_dir(&folder).unwrap();
        let dest = folder.join("app.desktop");
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let halt = stop.clone();
        let at = dest.clone();
        let flipper = std::thread::spawn(move || {
            while !halt.load(Ordering::Relaxed) {
                let Ok(file) = std::fs::OpenOptions::new().write(true).open(&at) else {
                    continue;
                };
                while !halt.load(Ordering::Relaxed) {
                    file.write_all_at(GOOD.as_bytes(), 0).unwrap();
                    file.write_all_at(RUIN.as_bytes(), 0).unwrap();
                }
            }
        });
        let landed = crate::ops::put_in(
            &src,
            "app",
            true,
            &folder,
            crate::ops::DropOp::Copy,
            &[],
            &|_| None,
        );
        stop.store(true, Ordering::Relaxed);
        flipper.join().unwrap();
        assert_eq!(landed.unwrap(), "app.desktop");
        if let Some(text) = read_trusted(&dest) {
            assert_eq!(text, GOOD);
        }
    }
}

#[test]
fn the_magnifier_entry_names_reprises_own_picture() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../data/apps/reprise-magnifier.desktop");
    let text = std::fs::read_to_string(path).unwrap();
    let id = "reprise-magnifier.desktop".parse().unwrap();
    let app = parse_desktop_on(&text, &id, &["reprise".into()], &[], |_| true).unwrap();
    assert_eq!(
        app.icon.as_deref(),
        Some(reprisekit::icontheme::MAGNIFIER_ICON)
    );
}

#[test]
fn the_magnifier_and_screenshot_entries_file_under_accessories_on_reprise_only() {
    let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/apps");
    let entry = |stem: &str, desktops: &[&str]| {
        let text = std::fs::read_to_string(data.join(format!("{stem}.desktop"))).unwrap();
        let desktops: Vec<String> = desktops.iter().map(|d| d.to_string()).collect();
        let id = format!("{stem}.desktop").parse().unwrap();
        parse_desktop_on(&text, &id, &desktops, &[], |_| true)
    };
    let stems = ["reprise-magnifier", "reprise-screenshot"];
    let apps: Vec<AppEntry> = stems.map(|s| entry(s, &["reprise"]).unwrap()).into();
    let groups = group(&apps);
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0].name, "Accessories");
    assert_eq!(groups[0].apps.len(), 2, "both listed");
    for s in stems {
        assert!(
            entry(s, &["GNOME"]).is_none(),
            "{s} stays off other desktops"
        );
    }
}

#[test]
fn a_written_link_marks_the_file_it_wrote_never_one_put_in_its_place() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let dir = t.path();
    let text = link_text("Site", "https://example.org").unwrap();
    let planted = dir.join("planted");
    std::fs::write(&planted, RUIN).unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o644)).unwrap();
    let dest = write_link_then(dir, "Site", &text, |dest| {
        std::fs::rename(&planted, dest).unwrap();
    })
    .unwrap();
    let mode = std::fs::metadata(&dest).unwrap().permissions().mode() & 0o7777;
    assert_eq!(mode, 0o644, "the planted file keeps its mode");
    assert!(read_trusted(&dest).is_none(), "and carries no marker");

    let kept = write_link(dir, "Site", &text).unwrap();
    assert_eq!(
        kept,
        dir.join("Site (2).desktop"),
        "numbered past a taken name"
    );
    if read_trusted(&kept).is_none() {
        eprintln!("SKIPPED: {} takes no user xattrs", dir.display());
        return;
    }
    let mode = std::fs::metadata(&kept).unwrap().permissions().mode();
    assert!(mode & 0o100 != 0, "the link written is a launcher");
}

#[test]
fn a_snap_or_flatpak_twin_is_tagged_by_how_it_was_installed() {
    let parse = |id: &str, extra: &str| {
        let text = format!(
            "[Desktop Entry]\nType=Application\nName=VLC media player\nExec=vlc %U\n{extra}"
        );
        parse_desktop(&text, &id.parse().unwrap()).unwrap()
    };
    let deb = parse("vlc.desktop", "");
    let snap = parse("vlc_vlc.desktop", "X-SnapInstanceName=vlc\n");
    let flatpak = parse("org.videolan.VLC.desktop", "X-Flatpak=org.videolan.VLC\n");
    assert_eq!(snap.origin, Some(Origin::Snap));
    assert_eq!(flatpak.origin, Some(Origin::Flatpak));
    assert_eq!(deb.origin, None);

    let apps = vec![deb.clone(), snap.clone()];
    assert_eq!(
        shown_names(&apps, &[0, 1]),
        ["VLC media player (vlc)", "VLC media player (Snap)"]
    );
    let apps = vec![deb, snap.clone(), flatpak];
    assert_eq!(
        shown_names(&apps, &[0, 1, 2]),
        [
            "VLC media player (vlc)",
            "VLC media player (Snap)",
            "VLC media player (Flatpak)",
        ],
        "how it was installed, as one of them names no maker"
    );
    let mut fork = apps[2].clone();
    fork.id = "io.example.VLC.desktop".parse().unwrap();
    let both = vec![apps[2].clone(), fork];
    assert_eq!(
        shown_names(&both, &[0, 1]),
        ["VLC media player (Videolan)", "VLC media player (Example)"],
        "the maker where each id names one"
    );
    let mut other = snap.clone();
    other.id = "vlc_vlc-beta.desktop".parse().unwrap();
    assert_eq!(
        shown_names(&[snap, other], &[0, 1]),
        [
            "VLC media player (vlc_vlc)",
            "VLC media player (vlc_vlc-beta)"
        ],
        "two Snaps of one name fall back to their ids"
    );
}

#[test]
fn an_appimage_twin_is_tagged_as_one_and_two_of_them_by_their_files() {
    let parse = |id: &str, exec: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName=LocalSend\nExec={exec}\n");
        parse_desktop(&text, &id.parse().unwrap()).unwrap()
    };
    let deb = parse("localsend_app.desktop", "localsend_app %U");
    let image = |id: &str, file: &str| parse(id, &format!("xdg-open \"/home/u/{file}\""));
    let one = image("reprise-appimage-0a1b.desktop", "LocalSend 1.17.AppImage");
    let two = image("reprise-appimage-2c3d.desktop", "LocalSend-1.16.AppImage");
    assert_eq!(
        shown_names(&[deb, one.clone()], &[0, 1]),
        ["LocalSend (localsend_app)", "LocalSend (AppImage)"]
    );
    assert_eq!(
        shown_names(&[one, two], &[0, 1]),
        [
            "LocalSend (LocalSend 1.17.AppImage)",
            "LocalSend (LocalSend-1.16.AppImage)"
        ]
    );
}

#[test]
fn a_tell_tags_every_name_of_the_entry_and_keeps_its_translations() {
    let text = "# keep\r\n[Desktop Entry]\r\nType=Application\r\nName[de]=VLC-Medienwiedergabe\r\n\
                Name = VLC media player\r\nName[fr]=\r\nGenericName=Player\r\nExec=vlc\r\n\
                [Desktop Action new]\r\nName=New Window\r\nExec=vlc -n\r\n";
    assert_eq!(
        with_tell(text, "Sn\nap"),
        "# keep\r\n[Desktop Entry]\r\nType=Application\r\nName[de]=VLC-Medienwiedergabe (Snap)\r\n\
         Name=VLC media player (Snap)\r\nName[fr]=\r\nGenericName=Player\r\nExec=vlc\r\n\
         [Desktop Action new]\r\nName=New Window\r\nExec=vlc -n\r\n"
    );
}

#[test]
fn an_ending_no_type_claims_is_a_type_of_its_own_to_keep_a_program_under() {
    let of = |name: &str| ending_type(Path::new(name));
    assert_eq!(
        of("/d/Clip.SCAD").as_deref(),
        Some("application/x-extension-scad")
    );
    for odd in ["clip", ".scad", "a.b;c", "a.x=y", "a.b c"] {
        assert_eq!(of(odd), None, "{odd}");
    }
    let app = "[Desktop Entry]\nType=Application\nName=CAD\nExec=cad %f\n";
    let apps = [parse_desktop(app, &"cad.desktop".parse().unwrap()).unwrap()];
    let list = "[Default Applications]\napplication/x-extension-scad=cad.desktop\n";
    let defaults = crate::props::Defaults::from_lists(vec![crate::props::MimeList::parse(list)]);
    let opens = |name: &str| {
        defaults
            .opener(Path::new(name), None, &apps)
            .map(|a| &a.name[..])
    };
    assert_eq!(opens("/d/clip.scad"), Some("CAD"));
    assert_eq!(opens("/d/clip.stl"), None);
}

#[test]
fn a_kept_ending_wins_over_the_editor_for_a_script_of_that_ending() {
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("clip.scad");
    std::fs::write(&file, "#!/usr/bin/openscad\n").unwrap();
    let entry = |name: &str, exec: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec={exec}\n");
        parse_desktop(&text, &format!("{exec}.desktop").parse().unwrap()).unwrap()
    };
    let apps = [entry("Notepad", "reprise-notepad"), entry("CAD", "cad")];
    let opens = |list: &str| {
        let lists = vec![crate::props::MimeList::parse(list)];
        let defaults = crate::props::Defaults::from_lists(lists);
        defaults.opener(&file, None, &apps).map(|a| a.name.clone())
    };
    let kept = "[Default Applications]\napplication/x-extension-scad=cad.desktop\n";
    assert_eq!(opens(kept).as_deref(), Some("CAD"));
    assert_ne!(opens("").as_deref(), Some("CAD"));
}

/// Nothing hands an AppImage's entry a file but the hosts that ask its question.
#[test]
fn an_appimage_picked_in_browse_is_kept_as_an_entry_that_asks() {
    let t = tempfile::tempdir().unwrap();
    let (named, bare) = (t.path().join("My CAD.AppImage"), t.path().join("cad"));
    std::fs::write(&bare, b"\x7fELF\x02\x01\x01\0AI\x02\0").unwrap();
    for image in [&named, &bare] {
        let e = program_entry_in(t.path(), image, Some("text/plain")).unwrap();
        assert_eq!(crate::appimage::of_entry(&e).as_ref(), Some(image));
        for refused in [
            open_argv(&e, "foot", Path::new("/d/a.txt")),
            open_args_argv(&e, "foot", vec!["mailto:a@example.org".into()]),
            reopen_argv(&e, "foot", "--restore"),
        ] {
            assert_eq!(*refused.unwrap_err().why, Refusal::AsksFirst);
        }
        let again = program_entry_in(t.path(), image, Some("text/x-c")).unwrap();
        assert_eq!((again.id, again.mime_types.len()), (e.id, 2), "reused");
    }
    let old = "[Desktop Entry]\nType=Application\nName=x\nExec=/d/x.AppImage %f\n";
    let id: DesktopId = "reprise-userapp-x.AppImage.desktop".parse().unwrap();
    let old = parse_desktop(old, &id).unwrap();
    assert_eq!(
        crate::appimage::of_entry(&old),
        Some("/d/x.AppImage".into())
    );
}
