use super::*;
use std::io::Read;

fn line(a: &str) -> Vec<String> {
    a.split('|').map(String::from).collect()
}

fn run(v: &Verb) -> (&'static str, String) {
    let (tool, args) = v.command();
    (tool, args.join("|"))
}

#[test]
fn each_verb_round_trips_through_its_command_line() {
    let all = vec![
        Verb::Add {
            name: "Lab".into(),
            uri: "ipp://lab.local/ipp/print".into(),
            driver: Driver::Ppd("drv:///sample.drv/generic.ppd".into()),
            info: "Lab printer".into(),
            location: "-x Room 2".into(),
        },
        Verb::Add {
            name: "Lab2".into(),
            uri: "socket://10.0.0.9".into(),
            driver: Driver::Raw,
            info: String::new(),
            location: String::new(),
        },
        Verb::Delete("Lab".into()),
        Verb::Enable("Lab".into()),
        Verb::Disable("Lab".into()),
        Verb::Accept("Lab".into()),
        Verb::Reject("Lab".into()),
        Verb::Default("Lab".into()),
        Verb::Info("Lab".into(), "Lab printer".into()),
        Verb::Location("Lab".into(), String::new()),
        Verb::Device("Lab".into(), "usb://HP/P1102?serial=A@B".into()),
        Verb::Share("Lab".into(), true),
        Verb::PpdOption("Lab".into(), "media".into(), "iso_a4_210x297mm".into()),
        Verb::QueueDefault("Lab".into(), "print-quality".into(), "4".into()),
        Verb::DropDefault("Lab".into(), "sides".into()),
        Verb::QueueSetting(
            "Lab".into(),
            "job-sheets-default".into(),
            "none,none".into(),
        ),
        Verb::MoveJobs("Lab".into(), "Office".into()),
        Verb::Cancel(4),
        Verb::Purge(5),
        Verb::Hold(6),
        Verb::Release(7),
        Verb::Restart(8),
        Verb::Devices {
            secs: 10,
            exclude: vec!["dnssd".into(), "snmp".into()],
        },
        Verb::Devices {
            secs: 5,
            exclude: Vec::new(),
        },
    ];
    let args: Vec<String> = all.iter().flat_map(Verb::args).collect();
    assert_eq!(parse(&args), Ok(all));
}

#[test]
fn each_verb_runs_one_tool_with_each_value_its_own_argument() {
    let add = |driver| Verb::Add {
        name: "Lab".into(),
        uri: "ipp://lab.local/ipp/print".into(),
        driver,
        info: "Lab printer".into(),
        location: "-x Room 2".into(),
    };
    assert_eq!(
        run(&add(Driver::Everywhere)),
        (
            "lpadmin",
            "-p|Lab|-v|ipp://lab.local/ipp/print|-m|everywhere|-D|Lab printer|-L|-x Room 2\
             |-o|printer-is-shared=false|-E"
                .into()
        ),
        "a value starting with - stays the argument of its flag"
    );
    assert!(run(&add(Driver::Stdin)).1.contains("|-P|/dev/stdin|"));
    let raw = run(&add(Driver::Raw)).1;
    assert!(!raw.contains("-m") && !raw.contains("-P"), "{raw}");
    let n = || "Lab".to_string();
    for (v, want) in [
        (Verb::Delete(n()), ("lpadmin", "-x|Lab")),
        (Verb::Enable(n()), ("cupsenable", "Lab")),
        (Verb::Disable(n()), ("cupsdisable", "Lab")),
        (Verb::Accept(n()), ("cupsaccept", "Lab")),
        (Verb::Reject(n()), ("cupsreject", "Lab")),
        (Verb::Default(n()), ("lpadmin", "-d|Lab")),
        (Verb::Info(n(), "a b".into()), ("lpadmin", "-p|Lab|-D|a b")),
        (Verb::Location(n(), "a".into()), ("lpadmin", "-p|Lab|-L|a")),
        (
            Verb::Device(n(), "lpd://h/q".into()),
            ("lpadmin", "-p|Lab|-v|lpd://h/q"),
        ),
        (
            Verb::Share(n(), false),
            ("lpadmin", "-p|Lab|-o|printer-is-shared=false"),
        ),
        (
            Verb::PpdOption(n(), "Duplex".into(), "None".into()),
            ("lpadmin", "-p|Lab|-o|Duplex=None"),
        ),
        (
            Verb::QueueDefault(n(), "media".into(), "na_letter_8.5x11in".into()),
            ("lpadmin", "-p|Lab|-o|media-default=na_letter_8.5x11in"),
        ),
        (
            Verb::DropDefault(n(), "media".into()),
            ("lpadmin", "-p|Lab|-R|media-default"),
        ),
        (
            Verb::QueueSetting(n(), "printer-op-policy".into(), "default".into()),
            ("lpadmin", "-p|Lab|-o|printer-op-policy=default"),
        ),
        (
            Verb::MoveJobs(n(), "Office".into()),
            ("lpmove", "Lab|Office"),
        ),
        (Verb::Cancel(4), ("cancel", "4")),
        (Verb::Purge(4), ("cancel", "-x|4")),
        (Verb::Hold(4), ("lp", "-i|4|-H|hold")),
        (Verb::Release(4), ("lp", "-i|4|-H|resume")),
        (Verb::Restart(4), ("lp", "-i|4|-H|restart")),
        (
            Verb::Devices {
                secs: 10,
                exclude: vec!["dnssd".into()],
            },
            ("lpinfo", "-l|--timeout|10|--exclude-schemes|dnssd|-v"),
        ),
    ] {
        assert_eq!(run(&v), (want.0, want.1.to_string()), "{v:?}");
    }
}

#[test]
fn names_cupsd_or_a_tool_would_misread_are_refused() {
    let long = "p".repeat(MAX_NAME + 1);
    for bad in [
        "", "-x", "a b", "a/b", "a#b", "a@b", "a?b", "a'b", "a\"b", "a\\b", "a\x7fb", "a\nb",
        "a\tb", &long,
    ] {
        assert_eq!(
            parse(&line(&format!("delete|{bad}"))),
            Err(Refused::Name),
            "{bad:?}"
        );
        assert_eq!(
            parse(&line(&format!("move-jobs|Lab|{bad}"))),
            Err(Refused::Name),
            "{bad:?}"
        );
    }
    assert!(parse(&line("delete|Bürodrucker")).is_ok());
}

#[test]
fn an_address_with_a_user_name_or_no_scheme_is_refused() {
    for uri in [
        "smb://ann:secret@server/lab",
        "smb://dom;u:p@h",
        "ipp://u:p@h/q",
        "socket:u:p@h",
    ] {
        assert_eq!(
            parse(&line(&format!("device|Lab|{uri}"))),
            Err(Refused::Userinfo),
            "{uri}"
        );
    }
    for uri in [
        "",
        "-v",
        "lab",
        "1ipp://h",
        "ipp://h/\nq",
        "file:/etc/shadow",
        "FILE:///etc/passwd",
        "File:/dev/null",
    ] {
        assert_eq!(
            parse(&line(&format!("device|Lab|{uri}"))),
            Err(Refused::Uri),
            "{uri:?}"
        );
    }
    for uri in [
        "ipp://h/printers/a@b",
        "usb://HP/P1102?serial=A@B",
        "socket://h:9100",
    ] {
        assert!(parse(&line(&format!("device|Lab|{uri}"))).is_ok(), "{uri}");
    }
}

#[test]
fn a_driver_named_as_a_path_is_refused() {
    for ppd in [
        "/etc/shadow",
        "../../etc/shadow",
        "lsb/../../x.ppd",
        "drv:///x/..",
        "drv:///%2e%2e/x.ppd",
    ] {
        assert_eq!(
            parse(&line(&format!("add|Lab|ipp://h/q|ppd:{ppd}|Lab|Room"))),
            Err(Refused::Driver),
            "{ppd}"
        );
    }
    for ppd in [
        "drv:///sample.drv/generic.ppd",
        "lsb/usr/hp/hp-laser.ppd",
        "a..b.ppd",
    ] {
        assert!(
            parse(&line(&format!("add|Lab|ipp://h/q|ppd:{ppd}|Lab|Room"))).is_ok(),
            "{ppd}"
        );
    }
}

#[test]
fn option_values_lpadmin_would_split_and_queue_settings_by_another_verb_are_refused() {
    for v in ["", "a b", "a'b", "a\"b", "a\\b", "{a}", "a\nb"] {
        assert_eq!(
            parse(&line(&format!("ppd-option|Lab|Duplex|{v}"))),
            Err(Refused::Value),
            "{v:?}"
        );
    }
    for k in [
        "printer-op-policy",
        "device-uri",
        "job-sheets-default",
        "requesting-user-name-allowed",
        "port-monitor",
        "media-default",
        "-o",
        "a=b",
        "",
    ] {
        assert_eq!(
            parse(&line(&format!("ppd-option|Lab|{k}|x"))),
            Err(Refused::Option),
            "{k:?}"
        );
    }
    assert_eq!(
        parse(&line("queue-setting|Lab|device-uri|file:/dev/null")),
        Err(Refused::Option)
    );
    assert_eq!(
        parse(&line("queue-default|Lab|a b|x")),
        Err(Refused::Option)
    );
}

#[test]
fn a_control_character_anywhere_in_an_add_is_refused() {
    for c in ['\n', '\r', '\x7f', '\u{1b}', '\u{85}'] {
        for field in 1..5 {
            let mut a = line("add|Lab|ipp://h/q|ppd:drv:///sample.drv/generic.ppd|Lab|Room");
            a[field + 1].push(c);
            assert!(parse(&a).is_err(), "{c:?} in field {field}");
        }
    }
}

#[test]
fn odd_command_lines_are_refused_whole() {
    for bad in [
        "",
        "frobnicate|Lab",
        "delete",
        "delete|Lab|enable",
        "share|Lab|yes",
        "cancel|0",
        "cancel|-4",
        "cancel|+4",
        "cancel|99999999999",
        "devices|0|",
        "devices|601|",
        "devices|10|DNSSD",
        "devices|10|dnssd,,snmp",
        "add|Lab|ipp://h/q|drv:///x.ppd|a|b",
        "add|Lab|ipp://h/q|ppd:-x|a|b",
        "add|A|ipp://h/q|stdin|a|b|add|B|ipp://h/q|stdin|a|b",
    ] {
        assert!(parse(&line(bad)).is_err(), "{bad:?}");
    }
    let many: Vec<String> = (0..=MAX_VERBS).flat_map(|_| line("enable|Lab")).collect();
    assert_eq!(parse(&many), Err(Refused::Usage));
}

#[test]
fn the_sealed_copy_reads_back_from_its_start_and_refuses_writes() {
    let mut f = sealed(b"*PPD-Adobe: \"4.3\"\n").expect("memfd");
    let mut back = String::new();
    f.read_to_string(&mut back).expect("read");
    assert_eq!(back, "*PPD-Adobe: \"4.3\"\n");
    assert!(f.write_all(b"x").is_err(), "sealed against writes");
}

#[test]
fn the_polkit_action_runs_this_helper() {
    let policy = include_str!("../../../../data/polkit-1/actions/org.reprise.printers.policy");
    assert!(policy.contains(&format!(
        "<annotate key=\"org.freedesktop.policykit.exec.path\">{PATH}</annotate>"
    )));
}
