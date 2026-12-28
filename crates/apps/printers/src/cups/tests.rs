use super::*;
use repriseapp::print::cups::user_default;

fn group(attrs: Vec<(&str, Vec<Value>)>) -> ipp::Group {
    ipp::Group {
        tag: PRINTER,
        attrs: attrs.into_iter().map(|(n, v)| ipp::Attr { name: n.into(), values: v }).collect(),
    }
}

#[test]
fn a_printer_reads_its_state_and_reasons() {
    let g = group(vec![
        ("printer-name", vec![Value::name("Laser")]),
        ("printer-state", vec![Value::Enum(5)]),
        ("printer-state-reasons", vec![Value::keyword("paused")]),
        ("printer-is-shared", vec![Value::Bool(true)]),
        ("queued-job-count", vec![Value::Int(2)]),
    ]);
    let p = Printer::from_group(&g);
    assert_eq!(p.name, "Laser");
    assert!(p.paused());
    assert_eq!(p.status_word(), "Paused");
    assert!(p.shared);
    assert_eq!(p.queued, 2);

    let g = group(vec![
        ("printer-state", vec![Value::Enum(5)]),
        (
            "printer-state-reasons",
            vec![Value::keyword("paused"), Value::keyword("media-empty-error")],
        ),
    ]);
    let p = Printer::from_group(&g);
    assert!(!p.paused(), "an error is not a pause");
    assert_eq!(p.status_word(), "Error: Media empty");

    let idle =
        Printer::from_group(&group(vec![("printer-state-reasons", vec![Value::keyword("none")])]));
    assert!(idle.reasons.is_empty());
    assert_eq!(idle.status_word(), "Ready");
}

#[test]
fn a_printing_printer_shows_its_state_message_after_the_word() {
    const UNREACHABLE: &str = "The printer may not exist or is unavailable at this time.";
    let printing = |message: &str| {
        Printer::from_group(&group(vec![
            ("printer-state", vec![Value::Enum(4)]),
            ("printer-state-reasons", vec![Value::keyword("none")]),
            ("printer-state-message", vec![Value::text(message)]),
        ]))
    };
    assert_eq!(printing(UNREACHABLE).status_word(), format!("Printing: {UNREACHABLE}"));
    for bare in ["", "Printing."] {
        assert_eq!(printing(bare).status_word(), "Printing", "{bare:?}");
    }
    assert_eq!(
        printing("Waiting\n for   the\tprinter.").status_word(),
        "Printing: Waiting for the printer.",
        "the message on one line"
    );
    assert!(printing(UNREACHABLE).problem().is_none(), "a message is no error reason");
}

#[test]
fn a_job_names_its_printer_from_its_uri() {
    let g = group(vec![
        ("job-id", vec![Value::Int(7)]),
        ("job-printer-uri", vec![Value::uri("ipp://localhost/printers/Front%20Desk")]),
        ("job-state", vec![Value::Enum(4)]),
        ("job-name", vec![Value::name("report.pdf")]),
    ]);
    let j = Job::from_group(&g);
    assert_eq!(j.id, 7);
    assert_eq!(j.printer, "Front Desk");
    assert_eq!(j.state, JobState::Held);
    assert_eq!(j.status_word(), "Paused");
    assert_eq!(printer_uri("Front Desk"), "ipp://localhost/printers/Front%20Desk");
}

#[test]
fn the_users_default_reads_and_writes_in_lpoptions() {
    assert_eq!(user_default(""), None);
    let text = "Dest Other sides=one-sided\nDefault Laser/draft media=a4\n";
    assert_eq!(user_default(text), Some("Laser".into()));
    let new = with_user_default(text, "Inkjet");
    assert_eq!(new, "Default Inkjet\nDest Other sides=one-sided\nDest Laser/draft media=a4\n");
    assert_eq!(user_default(&new), Some("Inkjet".into()));
    assert_eq!(own_default_in(&new, text), Some("Inkjet".into()));
    assert_eq!(
        own_default_in("Dest Other\n", text),
        Some("Laser".into()),
        "the system's lpoptions names it when the user's does not"
    );
    assert_eq!(own_default_in("", ""), None);
}

#[test]
fn a_rename_renames_the_users_lines_and_takes_the_default_the_system_lpoptions_names() {
    let system = "Default Laser\nDest Laser media=a4\n";
    for (user, system, after) in [
        ("", system, "Default Office\n"),
        ("Dest Other sides=one-sided\n", system, "Default Office\nDest Other sides=one-sided\n"),
        ("Default Laser media=a4\n", "", "Default Office media=a4\n"),
        ("Default Inkjet\n", system, "Default Inkjet\n"),
        ("", "Default Inkjet\n", ""),
        (
            "Dest Laser media=a4 note=Laser\nDest Laser/draft print-quality=3\nDest Laser2 sides=one-sided",
            "",
            "Dest Office media=a4 note=Laser\nDest Office/draft print-quality=3\nDest Laser2 sides=one-sided",
        ),
    ] {
        assert_eq!(with_renamed(user, system, "Laser", "Office"), after, "{user:?}, {system:?}");
    }
}

#[test]
fn devices_are_driverless_over_ipp() {
    assert!(driverless_uri("ipp://10.0.0.5/ipp/print"));
    assert!(driverless_uri("dnssd://Office%20Jet._ipp._tcp.local/?uuid=1"));
    assert!(!driverless_uri("dnssd://Office%20Jet._pdl-datastream._tcp.local/"));
    assert!(!driverless_uri("dnssd://Lab._ipp._tcp.x._pdl-datastream._tcp.local/"));
    assert!(!driverless_uri("usb://HP/LaserJet?serial=1"));
    let d = Device {
        uri: "usb://HP/LaserJet".into(),
        info: "HP LaserJet".into(),
        class: "direct".into(),
        ..Default::default()
    };
    assert_eq!(d.label(), "HP LaserJet (connected to this computer)");
    assert_eq!(d.maker(), "", "no device ID and no make and model");
    let found = Device {
        uri: "ipps://Lab._ipps._tcp.local/".into(),
        info: "Lab (driverless)".into(),
        make_model: "Example Printer".into(),
        device_id: "MFG:Example;MDL:Printer;CMD:PDF;".into(),
        ..Default::default()
    };
    assert_eq!(found.label(), "Lab (network, no driver needed)");
    assert_eq!(found.maker(), "Example");
    let pdf = Device { make_model: "Virtual PDF Printer".into(), ..Default::default() };
    assert_eq!(pdf.maker(), "Virtual");
}

#[test]
fn options_read_supported_and_default() {
    let g = group(vec![
        (
            "media-supported",
            vec![Value::keyword("iso_a4_210x297mm"), Value::keyword("na_letter_8.5x11in")],
        ),
        ("media-default", vec![Value::keyword("iso_a4_210x297mm")]),
        ("print-quality-supported", vec![Value::Enum(3), Value::Enum(4)]),
        ("print-quality-default", vec![Value::Enum(4)]),
    ]);
    let o = options_of(&g);
    assert_eq!(o.media.choices.len(), 2);
    assert_eq!(o.media.default.as_deref(), Some("iso_a4_210x297mm"));
    assert_eq!(o.quality.choices, ["3", "4"]);
    assert_eq!(o.quality.default.as_deref(), Some("4"));
    assert!(o.sides.choices.is_empty());
}

#[test]
fn a_printer_address_loses_its_user_and_password_in_logs_and_messages() {
    for password in ["hunter2", "hunt/er2", "2#hunter", "hun'ter"] {
        let url = format!("smb://alice:{password}@srv/queue");
        assert_eq!(without_userinfo(&url), "smb://srv/queue");
    }
    assert_eq!(
        without_userinfo("Bad device-uri \"ipp://bob@[::1]:631/ipp\" and ipp://h/p@x"),
        "Bad device-uri \"ipp://[::1]:631/ipp\" and ipp://h/p@x"
    );
    assert_eq!(without_userinfo("usb://HP/LaserJet"), "usb://HP/LaserJet");
    assert!(
        !sentence("bad device-uri smb://alice:hunter2@srv/q").contains("hunter2"),
        "cupsd's and cups-pk-helper's messages"
    );
    assert!(
        !Error::from(http::Error::Io("smb://alice:hunter2@srv/q".into()))
            .text()
            .contains("hunter2")
    );
    let change =
        Change { device_uri: Some("smb://alice:hunter2@srv/q".into()), ..Change::default() };
    let new = NewPrinter {
        name: "Laser".into(),
        device_uri: "ipp://alice:hunter2@srv/ipp".into(),
        driver: Driver::Everywhere,
        info: String::new(),
        location: String::new(),
    };
    for logged in [format!("{change:?}"), format!("{new:?}")] {
        assert!(!logged.contains("hunter2") && !logged.contains("alice"), "{logged}");
        assert!(logged.contains("://srv/"), "{logged}");
    }
}

fn client(helper: &Arc<pkhelper::fake::Fake>) -> Client {
    Client {
        server: Server { own: true, ..Server::find() },
        moved: false,
        user: "ann".into(),
        helper: helper.clone(),
        pkexec: false,
    }
}

#[test]
fn admin_operations_go_to_the_helper_only_when_cupsd_says_no() {
    let delete = || vec![Call::PrinterDelete("Laser".into())];

    let h = Arc::new(pkhelper::fake::Fake::installed());
    assert_eq!(client(&h).admin(Ok(()), delete), Ok(()));
    assert!(h.calls().is_empty());

    assert_eq!(client(&h).admin(Err(Error::Denied), delete), Ok(()));
    assert_eq!(h.calls(), delete());

    let h = Arc::new(pkhelper::fake::Fake::installed());
    let refused = Err(Error::Refused("Printer not found.".into()));
    assert_eq!(client(&h).admin(refused.clone(), delete), refused);
    assert!(h.calls().is_empty());

    for elsewhere in ["print.lan", "/run/user/1000/office.sock"] {
        let remote = Client { server: Server::of(Some(elsewhere), None), ..client(&h) };
        assert_eq!(remote.admin(Err(Error::Denied), delete), Err(Error::NeedsHelper));
        assert!(h.calls().is_empty(), "this computer's own Laser stays");
    }

    let h = Arc::new(pkhelper::fake::Fake::default());
    assert_eq!(client(&h).admin(Err(Error::Denied), delete), Err(Error::NeedsHelper));
    assert!(h.calls().is_empty());
    let text = Error::NeedsHelper.text();
    assert!(text.contains("administrator"), "{text}");
    assert!(!text.contains("cups"), "no config file or package: {text}");

    let h = Arc::new(pkhelper::fake::Fake {
        answer: Some(Error::NotAuthorized),
        ..pkhelper::fake::Fake::installed()
    });
    assert_eq!(client(&h).admin(Err(Error::Denied), delete), Err(Error::NotAuthorized));
    assert!(Error::NotAuthorized.text().contains("administrator's password"));
}

#[test]
fn changes_prompt_only_when_cupsd_refuses_the_account_and_a_helper_or_pkexec_is_there() {
    let refusing = FakeCupsd::start(|_| refused(0x0403));
    let mut c = refusing.client();
    assert_eq!(refuses_admin(&c), Some(true));
    assert_eq!(refusing.resources(), ["/admin/"]);
    let asked = refusing.sent(CUPS_GET_DEVICES);
    let schemes = asked.first(OPERATION).and_then(|g| g.str("include-schemes"));
    assert_eq!(schemes, Some("none"), "no backend searched");
    assert_eq!(prompts(&c, true), Prompts::default(), "without a helper nothing prompts");
    c.pkexec = true;
    let pkexec = Prompts { any: true, set_default: false, cancel_all: true };
    assert_eq!(prompts(&c, true), pkexec, "the account sets its own default");
    c.helper = Arc::new(pkhelper::fake::Fake::installed());
    let helper = Prompts { any: true, set_default: true, cancel_all: false };
    assert_eq!(prompts(&c, true), helper, "cancelling asks only for other people's");
    c.pkexec = false;
    assert_eq!(prompts(&c, true), helper);
    c.pkexec = true;
    assert_eq!(
        prompts(&c, false),
        Prompts::default(),
        "cupsd lets the account change printers itself"
    );
    assert_eq!(refusing.requests().len(), 1);
    let system_group = FakeCupsd::start(|_| ok());
    assert_eq!(refuses_admin(&system_group.client()), Some(false));
    let failing = FakeCupsd::start(|_| refused(0x0500));
    assert_eq!(
        refuses_admin(&failing.client()),
        Some(false),
        "the account passed and the search failed"
    );
    let silent = FakeCupsd::start(|_| None);
    assert_eq!(refuses_admin(&silent.client()), None);
    let gone = system_group.client();
    drop(system_group);
    assert_eq!(refuses_admin(&gone), None, "a cupsd that is down");
}

#[test]
fn a_device_scan_without_the_prompt_never_asks_the_helper() {
    let h = Arc::new(pkhelper::fake::Fake {
        found: std::collections::BTreeMap::from([
            ("device-uri:0".into(), "usb://HP/LaserJet?serial=1".into()),
            ("device-info:0".into(), "HP LaserJet".into()),
        ]),
        ..pkhelper::fake::Fake::installed()
    });
    assert_eq!(devices_after(&client(&h), Err(Error::Denied), 6, false), Err(Error::Denied));
    assert_eq!(*h.scans.lock().unwrap(), 0);

    let found = devices_after(&client(&h), Err(Error::Denied), 6, true).expect("devices");
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].uri, "usb://HP/LaserJet?serial=1");
    assert_eq!(*h.scans.lock().unwrap(), 1);

    let none = Arc::new(pkhelper::fake::Fake::default());
    for prompt in [false, true] {
        assert_eq!(
            devices_after(&client(&none), Err(Error::Denied), 6, prompt),
            Err(Error::NeedsHelper),
            "without the helper the account cannot add printers (prompt {prompt})"
        );
    }
}

#[test]
fn a_network_printer_cupsd_lists_too_shows_once_as_cupsds_unless_only_avahi_has_it_encrypted() {
    let cups = [
        Device {
            uri: "dnssd://Office%20Jet._ipp._tcp.local/?uuid=1".into(),
            info: "Office Jet".into(),
            make_model: "HP OfficeJet 5200".into(),
            class: "network".into(),
            device_id: "MFG:HP;MDL:OfficeJet 5200;".into(),
            ..Default::default()
        },
        Device {
            uri: "ipps://Lab._ipps._tcp.local/".into(),
            info: "Example Laser (driverless)".into(),
            class: "network".into(),
            ..Default::default()
        },
        Device {
            uri: "usb://Brother/HL-1110?serial=9".into(),
            info: "Brother HL-1110".into(),
            class: "direct".into(),
            ..Default::default()
        },
    ];
    let mut avahi = seen("Office Jet", "_ipp._tcp", "jet.local");
    avahi.extend(seen("Lab", "_ipp._tcp", "lab.local"));
    avahi.extend(seen("Attic", "_ipp._tcp", "attic.local"));
    let merged = merge(&cups, &avahi);
    assert_eq!(
        uris(&merged),
        [
            "dnssd://Attic._ipp._tcp.local/",
            "ipps://Lab._ipps._tcp.local/",
            "dnssd://Office%20Jet._ipp._tcp.local/?uuid=1",
            "usb://Brother/HL-1110?serial=9",
        ]
    );
    assert_eq!(merged[2].make_model, "HP OfficeJet 5200");
    assert_eq!(merge(&[], &avahi).len(), 3);

    let mut with_ipps = seen("Office Jet", "_ipps._tcp", "jet.local");
    with_ipps.extend(avahi.clone());
    assert_eq!(
        uris(&merge(&cups[..1], &with_ipps))[2],
        "dnssd://Office%20Jet._ipps._tcp.local/",
        "the same printer over its encrypted address"
    );
    let mut other_host = seen("Office Jet", "_ipps._tcp", "other.local");
    other_host.extend(seen("Office Jet", "_ipp._tcp", "jet.local"));
    assert_eq!(
        uris(&merge(&cups[..1], &other_host)),
        ["dnssd://Office%20Jet._ipp._tcp.local/?uuid=1", "dnssd://Office%20Jet._ipps._tcp.local/",],
        "another computer that takes the name does not stand in for cupsd's printer"
    );
}

#[test]
fn an_address_with_a_password_goes_to_this_computers_cupsd_alone() {
    let cupsd = FakeCupsd::start(|_| ok());
    let secret = "smb://alice:secret@srv/q";
    let added = NewPrinter {
        name: "Office".into(),
        device_uri: secret.into(),
        driver: Driver::Everywhere,
        info: String::new(),
        location: String::new(),
    };
    let lpoptions = std::env::temp_dir().join("reprise-no-such-lpoptions");
    let laser = laser_with_jobs(PrinterState::Idle, true);
    let typed = DeviceUri(secret.into());
    let change = || Change { device_uri: Some(secret.into()), ..Change::default() };
    let own = cupsd.client();
    let elsewhere = Client { server: Server { own: false, ..own.server.clone() }, ..own.clone() };
    let refused = Error::Refused(tr!("cups-password-elsewhere"));
    let (changes, adds) = (|r: &String| r.starts_with("add "), ["add Laser", "add Office"]);
    assert_eq!(modify(&elsewhere, "Laser", change()), Err(refused.clone()));
    assert_eq!(add(&elsewhere, &added), Err(refused.clone()));
    let renamed = rename_in(&elsewhere, "Laser", "Office", Some(&typed), &laser, &lpoptions);
    assert_eq!(renamed, Err(refused));
    assert_eq!(cupsd.requests().iter().filter(|r| changes(r)).count(), 0);
    assert_eq!(modify(&own, "Laser", change()), Ok(()));
    assert_eq!(add(&own, &added), Ok(Added::Done));
    let sent: Vec<String> = cupsd.requests().into_iter().filter(changes).collect();
    assert_eq!(sent, adds);
}

/// The device avahi-daemon's announcement of `name` as `kind` from `host` gives.
fn seen(name: &str, kind: &str, host: &str) -> Vec<Device> {
    let mut s = avahi::announced(name, kind, &[], 0);
    s.host = host.into();
    avahi::device(&s).into_iter().collect()
}

fn uris(devices: &[Device]) -> Vec<&str> {
    devices.iter().map(|d| d.uri.as_str()).collect()
}

#[test]
fn a_network_printer_shows_once_encrypted_and_without_a_driver() {
    let mut network = Vec::new();
    for name in ["Attic", "Lab"] {
        for kind in avahi::TYPES {
            network.extend(seen(name, kind, &format!("{name}.local")));
        }
    }
    let shown = merge(&[], &network);
    assert_eq!(uris(&shown), ["dnssd://Attic._ipps._tcp.local/", "dnssd://Lab._ipps._tcp.local/"]);
    assert!(shown.iter().all(Device::driverless));
}

#[test]
fn an_encrypted_address_wins_over_any_other_cupsd_lists_for_the_printer() {
    for kind in ["_ipp._tcp", "_pdl-datastream._tcp", "_printer._tcp"] {
        let mut cups = seen("Lab", kind, "lab.local");
        cups[0].origin = None;
        let mut network = seen("Lab", "_ipps._tcp", "lab.local");
        network.extend(seen("Lab", kind, "lab.local"));
        assert_eq!(uris(&merge(&cups, &network)), ["dnssd://Lab._ipps._tcp.local/"], "over {kind}");
    }
}

#[test]
fn one_name_announced_by_two_hosts_is_two_printers() {
    let mut network = seen("Lab", "_ipps._tcp", "other.local");
    network.extend(seen("Lab", "_ipp._tcp", "lab.local"));
    assert_eq!(
        uris(&merge(&[], &network)),
        ["dnssd://Lab._ipps._tcp.local/", "dnssd://Lab._ipp._tcp.local/"]
    );
}

#[test]
fn driverless_printers_of_one_model_show_by_their_network_names() {
    let found = |host: &str| Device {
        uri: format!("ipp://{host}._ipp._tcp.local/"),
        info: "Example Printer (driverless)".into(),
        class: "network".into(),
        ..Default::default()
    };
    let mut network = seen("Front Desk", "_ipp._tcp", "a.local");
    network.extend(seen("At\u{200b}tic", "_ipp._tcp", "b.local"));
    let shown = merge(&[found("Front%20Desk"), found("At%E2%80%8Btic")], &network);
    let labels: Vec<String> = shown.iter().map(Device::label).collect();
    assert_eq!(
        labels,
        ["Attic (network, no driver needed)", "Front Desk (network, no driver needed)"]
    );
}

#[test]
fn two_usb_printers_of_one_model_both_show_with_their_serial_numbers() {
    let usb = |serial: &str| Device {
        uri: format!("usb://HP/LaserJet?serial={serial}&interface=1"),
        info: "HP LaserJet".into(),
        class: "direct".into(),
        ..Default::default()
    };
    let labels = |d: &[Device]| d.iter().map(Device::label).collect::<Vec<_>>();
    let one = merge(&[usb("A1")], &seen("HP LaserJet", "_ipp._tcp", "hp.local"));
    assert_eq!(
        labels(&one),
        ["HP LaserJet (network, no driver needed)", "HP LaserJet (connected to this computer)"],
        "a USB printer and a network one of its name are two"
    );
    assert_eq!(
        labels(&merge(&[usb("A1"), usb("B%202%0A")], &[])),
        [
            "HP LaserJet (connected to this computer, serial number A1)",
            "HP LaserJet (connected to this computer, serial number B 2)"
        ]
    );
}

#[test]
fn a_change_becomes_one_helper_call_per_field() {
    let change = Change {
        info: Some("Front desk".into()),
        location: Some("Hall".into()),
        device_uri: Some("socket://10.0.0.9".into()),
        shared: Some(true),
        defaults: vec![
            ("media-default".into(), Value::keyword("iso_a4_210x297mm")),
            ("print-quality-default".into(), Value::Enum(5)),
        ],
    };
    let n = || "Laser".to_string();
    let fields = [
        Call::PrinterSetInfo(n(), "Front desk".into()),
        Call::PrinterSetLocation(n(), "Hall".into()),
        Call::PrinterSetDevice(n(), "socket://10.0.0.9".into()),
        Call::PrinterSetShared(n(), true),
    ];
    let calls = change.calls("Laser", false, &[]);
    assert_eq!(calls[..4], fields);
    assert_eq!(
        calls[4..],
        [
            Call::PrinterAddOptionDefault(n(), "media".into(), vec!["iso_a4_210x297mm".into()]),
            Call::PrinterAddOptionDefault(n(), "print-quality".into(), vec!["5".into()]),
        ]
    );
    assert!(Change::default().calls("Laser", false, &[]).is_empty());
}

#[test]
fn on_a_ppd_queue_the_helper_sets_the_ppd_and_clears_media_and_sides() {
    let change = Change {
        defaults: vec![
            ("media-default".into(), Value::keyword("iso_a4_210x297mm")),
            ("sides-default".into(), Value::keyword("one-sided")),
            ("print-quality-default".into(), Value::Enum(5)),
        ],
        ..Change::default()
    };
    let n = || "Laser".to_string();
    let v = |s: &str| vec![s.to_string()];
    assert_eq!(
        change.calls("Laser", true, &[]),
        [
            Call::PrinterAddOption(n(), "media".into(), v("iso_a4_210x297mm")),
            Call::PrinterAddOptionDefault(n(), "media".into(), vec![]),
            Call::PrinterAddOption(n(), "sides".into(), v("one-sided")),
            Call::PrinterAddOptionDefault(n(), "sides".into(), vec![]),
            Call::PrinterAddOption(n(), "print-quality".into(), v("5")),
            Call::PrinterAddOptionDefault(n(), "print-quality".into(), v("5")),
        ]
    );
}

const PPD: &str = "*PPD-Adobe: \"4.3\"
*DefaultPageSize: Letter
*PageSize Letter/Letter: \"\"
*PageSize A4/A4: \"\"
*PaperDimension Letter/Letter: \"612 792\"
*PaperDimension A4/A4: \"595 842\"
*DefaultDuplex: None
*Duplex None/Off: \"\"
*Duplex DuplexNoTumble/Long Edge: \"\"
";

fn printer_attrs(req: &Request) -> Vec<(String, Value)> {
    req.groups
        .iter()
        .filter(|g| g.tag == PRINTER)
        .flat_map(|g| &g.attrs)
        .map(|a| (a.name.clone(), a.values[0].clone()))
        .collect()
}

#[test]
fn device_settings_on_a_ppd_queue_upload_the_ppd_with_its_defaults() {
    let change = Change {
        defaults: vec![
            ("media-default".into(), Value::keyword("iso_a4_210x297mm")),
            ("sides-default".into(), Value::keyword("two-sided-short-edge")),
            ("print-color-mode-default".into(), Value::keyword("monochrome")),
        ],
        ..Change::default()
    };
    let req = change.clone().into_request("Laser", Some(PPD.as_bytes()), &[]);
    let ppd = String::from_utf8(req.data.clone()).expect("UTF-8");
    assert!(ppd.contains("*DefaultPageSize: A4\n"));
    assert!(ppd.contains("*DefaultDuplex: None\n"));
    assert_eq!(
        printer_attrs(&req),
        [
            ("media-default".into(), Value::Empty(ipp::DELETE_ATTR)),
            ("sides-default".into(), Value::keyword("two-sided-short-edge")),
            ("print-color-mode-default".into(), Value::keyword("monochrome")),
        ]
    );

    let req = change.clone().into_request("Laser", None, &[]);
    assert!(req.data.is_empty());
    assert_eq!(printer_attrs(&req), change.defaults);

    let same = Change {
        defaults: vec![("media-default".into(), Value::keyword("na_letter_8.5x11in"))],
        ..Change::default()
    };
    let req = same.into_request("Laser", Some(PPD.as_bytes()), &[]);
    assert!(req.data.is_empty(), "an unchanged PPD stays on the server");
    assert_eq!(printer_attrs(&req), [("media-default".into(), Value::Empty(ipp::DELETE_ATTR))]);
}

#[test]
fn a_colour_and_quality_without_a_preset_save_the_quality_their_fallback_prints() {
    let ppd = "*PPD-Adobe: \"4.3\"
*DefaultcupsPrintQuality: Normal
*cupsPrintQuality Normal/Normal: \"\"
*cupsPrintQuality High/High: \"\"
*DefaultColorModel: RGB
*ColorModel Gray/Grayscale: \"\"
*ColorModel RGB/Color: \"\"
*APPrinterPreset Gray/Black and White: \"*cupsPrintQuality Normal *ColorModel Gray
  com.apple.print.preset.quality mid com.apple.print.preset.output-mode monochrome\"
*End
*APPrinterPreset Color_High/Best Color: \"*cupsPrintQuality High *ColorModel RGB
  com.apple.print.preset.quality high com.apple.print.preset.output-mode color\"
*End
";
    let change = |color: &str| Change {
        defaults: vec![
            ("print-color-mode-default".into(), Value::keyword(color)),
            ("print-quality-default".into(), Value::Enum(5)),
        ],
        ..Change::default()
    };
    let quality = |c: Change| c.settled(ppd.as_bytes()).defaults[1].1.clone();
    assert_eq!(quality(change("monochrome")), Value::Enum(4));
    assert_eq!(quality(change("color")), Value::Enum(5));
}

#[test]
fn a_grey_choice_whose_fallback_preset_prints_colour_saves_colour() {
    let ppd = "*PPD-Adobe: \"4.3\"
*DefaultcupsPrintQuality: Normal
*cupsPrintQuality Normal/Normal: \"\"
*cupsPrintQuality High/High: \"\"
*DefaultColorModel: RGB
*ColorModel Gray/Grayscale: \"\"
*ColorModel RGB/Color: \"\"
*APPrinterPreset Gray_High/Best Black and White: \"*cupsPrintQuality High *ColorModel Gray
  com.apple.print.preset.quality high com.apple.print.preset.output-mode monochrome\"
*End
*APPrinterPreset Color/Color: \"*cupsPrintQuality Normal *ColorModel RGB
  com.apple.print.preset.quality mid com.apple.print.preset.output-mode color\"
*End
";
    let settled = |ppd: &str, color: &str, quality: i32| {
        Change {
            defaults: vec![
                ("print-color-mode-default".into(), Value::keyword(color)),
                ("print-quality-default".into(), Value::Enum(quality)),
            ],
            ..Change::default()
        }
        .settled(ppd.as_bytes())
        .defaults
    };
    assert_eq!(
        settled(ppd, "monochrome", 4),
        [
            ("print-color-mode-default".into(), Value::keyword("color")),
            ("print-quality-default".into(), Value::Enum(4)),
        ],
        "a grey normal-quality pair falls back to the colour preset"
    );
    assert_eq!(settled(ppd, "monochrome", 5)[0].1, Value::keyword("monochrome"));
    let black = ppd
        .replace("Gray\n  com", "Black\n  com")
        .replace("*ColorModel RGB/", "*ColorModel Black/Black Only: \"\"\n*ColorModel RGB/");
    assert_eq!(
        settled(&black, "monochrome", 5)[0].1,
        Value::keyword("monochrome"),
        "a grey preset that picks Black prints grey"
    );
}

#[test]
fn a_default_reported_twice_reads_as_the_ppds_and_the_next_change_deletes_the_queue_option() {
    let g = group(vec![
        ("media-default", vec![Value::keyword("iso_a5_148x210mm")]),
        ("sides-default", vec![Value::keyword("two-sided-short-edge")]),
        ("media-default", vec![Value::keyword("na_letter_8.5x11in")]),
        ("sides-default", vec![Value::keyword("one-sided")]),
    ]);
    let o = options_of(&g);
    assert_eq!(o.media.default.as_deref(), Some("na_letter_8.5x11in"));
    assert_eq!(o.sides.default.as_deref(), Some("one-sided"));
    let stale = stale_in(&g);
    assert_eq!(stale, ["media-default", "sides-default"]);
    let once = group(vec![("media-default", vec![Value::keyword("iso_a4_210x297mm")])]);
    assert!(stale_in(&once).is_empty());

    let change = Change {
        defaults: vec![("sides-default".into(), Value::keyword("two-sided-long-edge"))],
        ..Change::default()
    };
    let req = change.clone().into_request("Laser", Some(PPD.as_bytes()), &stale);
    assert_eq!(
        printer_attrs(&req),
        [
            ("media-default".into(), Value::Empty(ipp::DELETE_ATTR)),
            ("sides-default".into(), Value::Empty(ipp::DELETE_ATTR)),
        ]
    );
    let n = || "Laser".to_string();
    assert_eq!(
        change.calls("Laser", true, &stale),
        [
            Call::PrinterAddOptionDefault(n(), "media".into(), vec![]),
            Call::PrinterAddOption(n(), "sides".into(), vec!["two-sided-long-edge".into()]),
            Call::PrinterAddOptionDefault(n(), "sides".into(), vec![]),
        ]
    );
}

#[test]
fn a_helper_rename_is_refused_while_jobs_wait_or_print() {
    let job = |state| Job { printer: "Laser".into(), state, ..Job::default() };
    let with = |state| Snapshot { jobs: vec![job(state)], ..Snapshot::default() };
    for state in [JobState::Pending, JobState::Printing] {
        assert_eq!(
            helper_rename_refusal("Laser", &with(state)),
            Some(Error::Refused(
                "Laser can be renamed once no documents are waiting or printing on it.".into()
            ))
        );
        assert_eq!(helper_rename_refusal("Other", &with(state)), None);
    }
    assert_eq!(helper_rename_refusal("Laser", &with(JobState::Held)), None);
}

#[test]
fn a_rename_takes_the_address_typed_in_the_same_apply() {
    let p =
        Printer { name: "Share".into(), device_uri: "smb://server/q".into(), ..Printer::default() };
    let device_uri = |req: &Request| {
        printer_attrs(req).into_iter().find(|(k, _)| k == "device-uri").map(|(_, v)| v)
    };
    let typed = DeviceUri("smb://u:p@server/q".into());
    assert_eq!(
        device_uri(&rename_request("Office", &p, Some(&typed), &Taken::default())),
        Some(Value::uri("smb://u:p@server/q"))
    );
    assert_eq!(
        device_uri(&rename_request("Office", &p, None, &Taken::default())),
        Some(Value::uri("smb://server/q"))
    );
    assert_eq!(
        helper_rename_calls("Share", "Office", Some(&typed), &[]),
        [
            Call::PrinterRename("Share".into(), "Office".into()),
            Call::PrinterSetDevice("Office".into(), "smb://u:p@server/q".into()),
        ]
    );
    assert_eq!(format!("{typed:?}"), "smb://server/q");
}

#[test]
fn a_rename_keeps_each_default_someone_set_that_the_ppd_does_not_hold() {
    // cupsd 2.4.21's for a queue without a PPD, then each of `set`.
    let taken = |ppd: Option<&[u8]>, set: &[(&str, Value)]| {
        let unset = [
            ("copies-default", Value::Int(1)),
            ("document-format-default", Value::mime("application/octet-stream")),
            ("finishings-default", Value::Enum(3)),
            ("job-cancel-after-default", Value::Int(10800)),
            ("job-hold-until-default", Value::keyword("no-hold")),
            ("job-priority-default", Value::Int(50)),
            ("notify-events-default", Value::keyword("job-completed")),
            ("notify-lease-duration-default", Value::Int(86400)),
            ("number-up-default", Value::Int(1)),
            ("orientation-requested-default", Value::Empty(0x13)),
            ("printer-op-policy", Value::name("default")),
        ];
        let attrs = (set.iter().chain(&unset))
            .map(|(k, v)| ipp::Attr { name: k.to_string(), values: vec![v.clone()] })
            .collect();
        let settings = ipp::Group { tag: PRINTER, attrs };
        Taken { ppd: ppd.map(<[u8]>::to_vec), settings, ..Taken::default() }
    };
    let set = [
        ("media-default", Value::keyword("iso_a4_210x297mm")),
        ("sides-default", Value::keyword("one-sided")),
        ("number-up-default", Value::Int(2)),
        ("finishings-default", Value::Enum(4)),
        ("fit-to-page-default", Value::Bool(true)),
        ("print-color-mode-default", Value::keyword("monochrome")),
        ("print-quality-default", Value::Enum(5)),
    ];
    let names = |t: &Taken| t.defaults().into_iter().map(|(k, _)| k).collect::<Vec<_>>();
    assert_eq!(names(&taken(None, &set)), set.clone().map(|(k, _)| k));
    let kept = taken(Some(b"*PPD-Adobe"), &set).defaults();
    assert_eq!(kept, set[2..].iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<Vec<_>>());
    assert!(taken(None, &[]).defaults().is_empty());
}

#[test]
fn adding_through_the_helper_names_the_driver_then_enables() {
    let mut p = NewPrinter {
        name: "Lab".into(),
        device_uri: "ipp://10.0.0.5/ipp/print".into(),
        driver: Driver::Everywhere,
        info: "Lab printer".into(),
        location: "Room 2".into(),
    };
    let tail = [
        Call::PrinterSetShared("Lab".into(), false),
        Call::PrinterSetEnabled("Lab".into(), true),
        Call::PrinterSetAcceptJobs("Lab".into(), true),
    ];
    let add = |ppd: &str| Call::PrinterAdd {
        name: "Lab".into(),
        uri: "ipp://10.0.0.5/ipp/print".into(),
        ppd: ppd.into(),
        info: "Lab printer".into(),
        location: "Room 2".into(),
    };
    assert_eq!(add_calls(&p)[0], add("everywhere"));
    assert_eq!(add_calls(&p)[1..], tail);
    p.driver = Driver::Ppd("drv:///sample.drv/generic.ppd".into());
    assert_eq!(add_calls(&p)[0], add("drv:///sample.drv/generic.ppd"));
    p.driver = Driver::File("/home/ann/laser.ppd".into());
    assert_eq!(
        add_calls(&p)[0],
        Call::PrinterAddWithPpdFile {
            name: "Lab".into(),
            uri: "ipp://10.0.0.5/ipp/print".into(),
            file: "/home/ann/laser.ppd".into(),
            info: "Lab printer".into(),
            location: "Room 2".into(),
        }
    );
    assert_eq!(add_calls(&p)[1..], tail);
}

#[test]
fn an_added_printer_is_not_shared_and_a_driver_file_too_large_for_one_is_refused() {
    let cupsd = FakeCupsd::start(|_| ok());
    let mut p = NewPrinter {
        name: "Lab".into(),
        device_uri: "cups-pdf:/".into(),
        driver: Driver::Everywhere,
        info: String::new(),
        location: String::new(),
    };
    assert_eq!(add(&cupsd.client(), &p), Ok(Added::Done));
    let sent = cupsd.sent(CUPS_ADD_MODIFY_PRINTER);
    let made = sent.first(PRINTER).expect("printer attributes");
    assert_eq!(made.bool("printer-is-shared"), Some(false));

    let image = tempfile::NamedTempFile::new().unwrap();
    image.as_file().set_len(1 << 30).unwrap();
    p.driver = Driver::File(image.path().into());
    assert!(matches!(add(&cupsd.client(), &p), Err(Error::Refused(_))));
}

#[test]
fn a_helper_call_failing_after_the_add_leaves_the_queue_added_unfinished() {
    let p = NewPrinter {
        name: "Lab".into(),
        device_uri: "cups-pdf:/".into(),
        driver: Driver::Everywhere,
        info: String::new(),
        location: String::new(),
    };
    let added = |answer_from| {
        let cupsd = FakeCupsd::start(|_| refused(0x0403));
        let helper = Arc::new(pkhelper::fake::Fake {
            installed: true,
            answer: Some(Error::Prompt(Told::TimedOut)),
            answer_from,
            ..Default::default()
        });
        let c = Client { helper: helper.clone(), ..cupsd.client() };
        (add(&c, &p), helper.calls())
    };
    let (r, calls) = added(1);
    assert_eq!(r, Ok(Added::Unfinished(Error::Prompt(Told::GaveUp))));
    assert_eq!(
        calls[1..],
        [Call::PrinterSetShared("Lab".into(), false)],
        "unsharing comes first after the add, and a failure stops there"
    );
    assert_eq!(added(0).0, Err(Error::Prompt(Told::TimedOut)), "a failed add made no queue");
    assert_eq!(added(usize::MAX).0, Ok(Added::Done));
}

#[test]
fn job_operations_map_to_the_helpers_job_calls() {
    assert_eq!(job_call(7, JobOp::Pause), Call::JobSetHoldUntil(7, "indefinite".into()));
    assert_eq!(job_call(7, JobOp::Resume), Call::JobSetHoldUntil(7, "no-hold".into()));
    assert_eq!(job_call(7, JobOp::Restart), Call::JobRestart(7));
    assert_eq!(job_call(7, JobOp::Cancel), Call::JobCancelPurge(7, false));
    assert_eq!(job_call(7, JobOp::Remove), Call::JobCancelPurge(7, true));
    let jobs = [(3, JobState::Pending), (9, JobState::Aborted)].map(|(id, state)| Job {
        id,
        state,
        ..Job::default()
    });
    assert_eq!(
        cancel_calls(&jobs),
        [Call::JobCancelPurge(3, false), Call::JobCancelPurge(9, true)],
        "a finished job is purged, the only way it leaves"
    );
}

#[test]
fn each_job_state_has_its_status_word_and_restart_needs_kept_files() {
    let words = [
        (3, JobState::Pending, "Waiting"),
        (4, JobState::Held, "Paused"),
        (5, JobState::Printing, "Printing"),
        (6, JobState::Stopped, "Stopped"),
        (7, JobState::Canceled, "Deleting"),
        (8, JobState::Aborted, "Error"),
        (9, JobState::Completed, "Printed"),
    ];
    for (code, state, word) in words {
        let g = group(vec![
            ("job-state", vec![Value::Enum(code)]),
            ("job-preserved", vec![Value::Bool(true)]),
        ]);
        let j = Job::from_group(&g);
        assert_eq!((j.state, j.status_word()), (state, word.to_string()));
        assert!(j.preserved);
        let restartable = matches!(
            state,
            JobState::Stopped | JobState::Canceled | JobState::Aborted | JobState::Completed
        );
        assert_eq!(j.restartable(), restartable, "{state:?} with its files");
        let gone = Job { preserved: false, ..j };
        assert_eq!(gone.restartable(), state == JobState::Stopped, "{state:?} without its files");
    }
}

#[test]
fn a_queue_lists_its_jobs_and_aborted_ones_by_number() {
    let job =
        |id, printer: &str, state| Job { id, printer: printer.into(), state, ..Job::default() };
    let s = Snapshot {
        jobs: vec![job(5, "Laser", JobState::Pending), job(6, "Inkjet", JobState::Held)],
        aborted: vec![job(2, "Laser", JobState::Aborted), job(3, "Inkjet", JobState::Aborted)],
        ..Snapshot::default()
    };
    let ids: Vec<i32> = s.queue_of("Laser").iter().map(|j| j.id).collect();
    assert_eq!(ids, [2, 5]);
    assert_eq!(s.documents_of("Laser").count(), 2);
    assert_eq!(s.jobs_of("Laser").count(), 1);
}

#[test]
fn a_rename_deletes_the_old_queue_when_making_the_new_one_the_default_fails() {
    let deleted = std::cell::Cell::new(false);
    let r = finish_rename("Laser", "Office", Some(Err(Error::NotAuthorized)), || {
        deleted.set(true);
        Ok(())
    });
    assert!(deleted.get());
    assert_eq!(
        r,
        Err(Error::Refused(format!(
            "Laser is now called Office, but Office could not be made the default printer. {}",
            Error::NotAuthorized.text()
        )))
    );

    assert_eq!(
        finish_rename("Laser", "Office", Some(Err(Error::Dismissed)), || Ok(())),
        Err(Error::Refused(
            "Laser is now called Office, but Office could not be made the default printer.".into()
        ))
    );
    assert_eq!(finish_rename("Laser", "Office", Some(Ok(())), || Ok(())), Ok(()));
}

/// Records every IPP request, its operation in `status`, and answers each with what `answer` builds
/// ([`ok`], [`refused`]).
pub(crate) struct FakeCupsd {
    path: std::path::PathBuf,
    seen: Arc<std::sync::Mutex<Vec<Response>>>,
    resources: Arc<std::sync::Mutex<Vec<String>>>,
    last: Arc<std::sync::Mutex<Vec<u8>>>,
}

impl FakeCupsd {
    /// `None` from `answer` closes the connection without a reply. No queue has a PPD.
    pub(crate) fn start<R: Into<Option<Request>>>(
        answer: impl Fn(&Response) -> R + Send + 'static,
    ) -> FakeCupsd {
        FakeCupsd::with_ppd(|| Some("HTTP/1.1 404 Not Found\r\n\r\n"), answer)
    }

    /// `ppd` answers each GET with a whole HTTP reply; `None` closes the connection without one.
    pub(crate) fn with_ppd<R: Into<Option<Request>>>(
        ppd: impl Fn() -> Option<&'static str> + Send + 'static,
        answer: impl Fn(&Response) -> R + Send + 'static,
    ) -> FakeCupsd {
        use std::io::{Read, Write};
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("reprise-fake-cupsd-{}-{n}", std::process::id()));
        std::fs::remove_file(&path).ok();
        let listener = std::os::unix::net::UnixListener::bind(&path).expect("bind");
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let resources = Arc::new(std::sync::Mutex::new(Vec::new()));
        let last = Arc::new(std::sync::Mutex::new(Vec::new()));
        let (log, posted, whole_last) = (seen.clone(), resources.clone(), last.clone());
        std::thread::spawn(move || {
            for mut s in listener.incoming().map_while(|s| s.ok()) {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                let whole = |raw: &[u8]| {
                    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
                    let head = String::from_utf8_lossy(&raw[..end]).to_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .map_or(0, |n| n.trim().parse().unwrap_or(0));
                    (raw.len() >= end + len).then(|| raw[end..end + len].to_vec())
                };
                let body = loop {
                    if let Some(body) = whole(&raw) {
                        break body;
                    }
                    match s.read(&mut buf) {
                        Ok(0) | Err(_) => break Vec::new(),
                        Ok(n) => raw.extend_from_slice(&buf[..n]),
                    }
                };
                let line = String::from_utf8_lossy(&raw[..raw.len().min(256)]).into_owned();
                let resource = line.split_whitespace().nth(1).unwrap_or("").to_string();
                posted.lock().unwrap().push(resource);
                if line.starts_with("GET ") {
                    s.write_all(ppd().unwrap_or_default().as_bytes()).ok();
                    continue;
                }
                let req = ipp::parse(&body).expect("an IPP request");
                *whole_last.lock().unwrap() = body;
                let reply = answer(&req).into();
                log.lock().unwrap().push(req);
                let Some(reply) = reply.map(|r| r.encode()) else {
                    continue;
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/ipp\r\nContent-Length: {}\r\n\r\n",
                    reply.len()
                );
                s.write_all(head.as_bytes()).ok();
                s.write_all(&reply).ok();
            }
        });
        FakeCupsd { path, seen, resources, last }
    }

    pub(crate) fn client(&self) -> Client {
        Client {
            server: Server { own: true, ..Server::of(self.path.to_str(), None) },
            moved: false,
            user: "ann".into(),
            helper: Arc::new(pkhelper::fake::Fake::default()),
            pkexec: false,
        }
    }

    /// Each request as its operation's name and the printer or job it names, with the queue a
    /// Move-Job sends to and the name a Print-Job prints under.
    pub(crate) fn requests(&self) -> Vec<String> {
        self.seen.lock().unwrap().iter().map(request_line).collect()
    }

    fn resources(&self) -> Vec<String> {
        self.resources.lock().unwrap().clone()
    }

    pub(crate) fn sent(&self, op: u16) -> Response {
        let seen = self.seen.lock().unwrap();
        seen.iter().find(|r| r.status == op).cloned().expect("sent")
    }
}

impl Drop for FakeCupsd {
    fn drop(&mut self) {
        std::fs::remove_file(&self.path).ok();
    }
}

pub(crate) fn ok() -> Request {
    Request::new(0)
}

pub(crate) fn refused(status: u16) -> Request {
    Request::new(status).op_attr("status-message", Value::text("Refused."))
}

fn request_line(r: &Response) -> String {
    let attr = |tag, name| {
        r.first(tag)
            .and_then(|g| g.str(name))
            .and_then(|u| u.rsplit('/').next())
            .unwrap_or("")
            .to_string()
    };
    match r.status {
        CUPS_ADD_MODIFY_PRINTER => format!("add {}", attr(OPERATION, "printer-uri")),
        CUPS_GET_CLASSES => "classes".into(),
        CUPS_ADD_MODIFY_CLASS => format!("class {}", attr(OPERATION, "printer-uri")),
        CUPS_MOVE_JOB => {
            format!("move {} to {}", attr(OPERATION, "printer-uri"), attr(JOB, "job-printer-uri"))
        }
        PRINT_JOB => {
            format!("print {} on {}", attr(OPERATION, "job-name"), attr(OPERATION, "printer-uri"))
        }
        GET_JOB_ATTRIBUTES => format!("read {}", attr(OPERATION, "job-uri")),
        GET_PRINTER_ATTRIBUTES => format!("read {}", attr(OPERATION, "printer-uri")),
        PAUSE_PRINTER => format!("pause {}", attr(OPERATION, "printer-uri")),
        CUPS_SET_DEFAULT => format!("default {}", attr(OPERATION, "printer-uri")),
        CUPS_DELETE_PRINTER => format!("delete {}", attr(OPERATION, "printer-uri")),
        CUPS_REJECT_JOBS => format!("reject {}", attr(OPERATION, "printer-uri")),
        CUPS_ACCEPT_JOBS => format!("accept {}", attr(OPERATION, "printer-uri")),
        GET_JOBS => {
            format!("{} jobs of {}", attr(OPERATION, "which-jobs"), attr(OPERATION, "printer-uri"))
        }
        op => format!("0x{op:04x}"),
    }
}

fn laser_with_jobs(state: PrinterState, accepting: bool) -> Snapshot {
    let job = |id, state| Job { id, printer: "Laser".into(), state, ..Job::default() };
    Snapshot {
        running: true,
        printers: vec![Printer {
            name: "Laser".into(),
            device_uri: "file:/dev/null".into(),
            state,
            accepting,
            ..Printer::default()
        }],
        jobs: vec![job(5, JobState::Pending), job(6, JobState::Pending), job(7, JobState::Held)],
        ..Snapshot::default()
    }
}

fn renamed_by_peer(cupsd: &FakeCupsd, s: &Snapshot, ppd: Option<Vec<u8>>) -> Result<()> {
    let taken = Taken { ppd, ..Taken::read(&cupsd.client(), "Laser")? };
    rename_by_peer(&cupsd.client(), "Laser", "Office", None, s, &taken)
}

#[test]
fn a_renamed_queue_is_made_in_the_old_ones_state_before_its_jobs_move() {
    let cases = [
        (PrinterState::Stopped, false, 5, "a paused queue not accepting"),
        (PrinterState::Stopped, true, 5, "a paused queue"),
        (PrinterState::Idle, true, 3, "an idle queue"),
    ];
    for (state, accepting, made_state, case) in cases {
        let cupsd = FakeCupsd::start(|_| ok());
        let s = laser_with_jobs(state, accepting);
        assert_eq!(renamed_by_peer(&cupsd, &s, None), Ok(()), "{case}");
        let mut expected = vec!["read Laser", "classes", "add Office"];
        if accepting {
            expected.push("reject Laser");
        }
        expected.extend([
            "move Laser to Office",
            "not-completed jobs of Laser",
            "aborted jobs of Laser",
            "delete Laser",
        ]);
        assert_eq!(cupsd.requests(), expected, "{case}: the jobs move once Office is made");
        let add = cupsd.sent(CUPS_ADD_MODIFY_PRINTER);
        let made = add.first(PRINTER).expect("printer attributes");
        assert_eq!(made.int("printer-state"), Some(made_state), "{case}");
        assert_eq!(made.bool("printer-is-accepting-jobs"), Some(accepting), "{case}");
    }
}

#[test]
fn a_renamed_queue_keeps_its_state_message_reasons_policies_users_banners_and_quotas() {
    let settings = [
        ("printer-state-message", vec![Value::text("Out of paper")]),
        (
            "printer-state-reasons",
            vec![
                Value::keyword("paused"),
                Value::keyword("media-empty-error"),
                Value::keyword("connecting-to-device"),
            ],
        ),
        ("printer-error-policy", vec![Value::name("stop-printer")]),
        ("printer-op-policy", vec![Value::name("authenticated")]),
        ("job-sheets-default", vec![Value::name("standard"), Value::name("none")]),
        ("requesting-user-name-denied", vec![Value::name("bob"), Value::name("eve")]),
        ("job-quota-period", vec![Value::Int(86400)]),
        ("job-k-limit", vec![Value::Int(1024)]),
        ("job-page-limit", vec![Value::Int(100)]),
    ];
    let reported = settings.clone();
    let cupsd = FakeCupsd::start(move |r| match request_line(r).as_str() {
        "read Laser" => reported.iter().fold(ok(), |req, (k, v)| req.add(PRINTER, k, v.clone())),
        _ => ok(),
    });
    let s = laser_with_jobs(PrinterState::Stopped, true);
    let ppd = Some(b"*PPD-Adobe: \"4.3\"\n".to_vec());
    assert_eq!(renamed_by_peer(&cupsd, &s, ppd), Ok(()));
    assert_eq!(
        cupsd.requests(),
        [
            "read Laser",
            "classes",
            "add Office",
            "add Office",
            "reject Laser",
            "move Laser to Office",
            "not-completed jobs of Laser",
            "aborted jobs of Laser",
            "delete Laser"
        ],
        "the reasons follow the PPD in a request of their own"
    );
    let seen = cupsd.seen.lock().unwrap();
    let made = seen[2].first(PRINTER).expect("printer attributes");
    for (k, v) in settings.iter().filter(|(k, _)| *k != "printer-state-reasons") {
        assert_eq!(made.get(k), Some(v.as_slice()), "Office is made with {k}");
    }
    assert_eq!(made.get("printer-state-reasons"), None);
    let reasons = seen[3].first(PRINTER).expect("printer attributes");
    assert_eq!(
        reasons.attrs,
        [ipp::Attr {
            name: "printer-state-reasons".into(),
            values: vec![Value::keyword("paused"), Value::keyword("media-empty-error")],
        }],
        "Office takes Laser's reasons but connecting-to-device"
    );
}

#[test]
fn a_renamed_queue_keeps_its_classes_defaults_and_personal_options_or_is_not_made() {
    let member = |n: &str| Value::uri(&format!("ipp://localhost:631/printers/{n}"));
    let class = move |name: &str, members: &[&str]| ipp::Group {
        tag: PRINTER,
        attrs: vec![
            ipp::Attr {
                name: "member-uris".into(),
                values: members.iter().map(|m| member(m)).collect(),
            },
            ipp::Attr { name: "printer-name".into(), values: vec![Value::name(name)] },
            ipp::Attr {
                name: "member-names".into(),
                values: members.iter().map(|m| Value::name(m)).collect(),
            },
        ],
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lpoptions");
    let own = "Default Inkjet\nDest Laser media=a4\n";
    for joins in [true, false] {
        std::fs::write(&path, own).unwrap();
        let asked = |r: &Response, name| {
            let names = r.first(OPERATION).and_then(|g| g.get("requested-attributes"));
            names.is_some_and(|n| n.contains(&Value::keyword(name)))
        };
        let cupsd = FakeCupsd::start(move |r| match request_line(r).as_str() {
            "read Laser" if asked(r, "printer-defaults") => ok()
                .printer_attr("number-up-default", Value::Int(2))
                .printer_attr("printer-is-accepting-jobs", Value::Bool(true)),
            "classes" => {
                let mut r = ok();
                r.groups.push(class("Attic", &["Inkjet"]));
                r.groups.push(class("Pool", &["Laser", "Inkjet"]));
                r
            }
            "class Pool" if !joins => refused(0x0400),
            _ => ok(),
        });
        let s = laser_with_jobs(PrinterState::Idle, true);
        let renamed = rename_in(&cupsd.client(), "Laser", "Office", None, &s, &path);
        let requests = cupsd.requests();
        assert_eq!(renamed.is_ok(), joins, "{renamed:?}");
        let gone = if joins { "delete Laser" } else { "delete Office" };
        assert_eq!(requests.last().map(String::as_str), Some(gone));
        assert!(!requests.contains(&"class Attic".into()));
        let made = cupsd.sent(CUPS_ADD_MODIFY_PRINTER);
        assert_eq!(made.first(PRINTER).and_then(|g| g.int("number-up-default")), Some(2));
        let joined = cupsd.sent(CUPS_ADD_MODIFY_CLASS);
        let office = Value::uri("ipp://localhost/printers/Office");
        assert_eq!(
            joined.first(PRINTER).and_then(|g| g.get("member-uris")),
            Some(&[member("Laser"), member("Inkjet"), office][..])
        );
        let after = if joins { own.replace("Laser", "Office") } else { own.into() };
        assert_eq!(std::fs::read_to_string(&path).unwrap(), after);
    }
}

#[test]
fn a_move_that_leaves_jobs_behind_goes_back_and_deletes_the_new_queue_once_it_is_empty() {
    let waits = |id| ok().add(JOB, "job-id", vec![Value::Int(id)]);
    for (kept, answer, error) in [
        ("", refused(0x0404), Error::Refused("Refused.".into())),
        ("Laser", ok(), Error::Denied),
        ("Office", refused(0x0404), Error::Refused("Refused.".into())),
    ] {
        let cupsd = FakeCupsd::start(move |r| match request_line(r).as_str() {
            "move Laser to Office" => answer.clone(),
            l if l.strip_prefix("not-completed jobs of ") == Some(kept) => waits(5),
            _ => ok(),
        });
        let s = laser_with_jobs(PrinterState::Stopped, true);
        assert_eq!(renamed_by_peer(&cupsd, &s, None), Err(error), "kept on {kept:?}");
        let mut expected =
            vec!["read Laser", "classes", "add Office", "reject Laser", "move Laser to Office"];
        if kept == "Laser" {
            expected.push("not-completed jobs of Laser");
        }
        expected.extend(["accept Laser", "move Office to Laser", "not-completed jobs of Office"]);
        if kept != "Office" {
            expected.extend(["aborted jobs of Office", "delete Office"]);
        }
        assert_eq!(cupsd.requests(), expected, "kept on {kept:?}");
    }
}

#[test]
fn a_queue_whose_jobs_could_not_be_listed_stays_and_takes_jobs_with_its_state_message() {
    let cupsd = FakeCupsd::start(|r| match request_line(r).as_str() {
        "read Laser" => {
            ok().add(PRINTER, "printer-state-message", vec![Value::text("Out of paper")])
        }
        "not-completed jobs of Laser" => refused(0x0500),
        _ => ok(),
    });
    let s = laser_with_jobs(PrinterState::Idle, true);
    assert_eq!(renamed_by_peer(&cupsd, &s, None), Err(Error::Refused("Refused.".into())));
    assert_eq!(
        cupsd.requests(),
        [
            "read Laser",
            "classes",
            "add Office",
            "reject Laser",
            "move Laser to Office",
            "not-completed jobs of Laser",
            "accept Laser",
            "add Laser",
            "move Office to Laser",
            "not-completed jobs of Office",
            "aborted jobs of Office",
            "delete Office"
        ]
    );
    let seen = cupsd.seen.lock().unwrap();
    let message = |i: usize, tag| seen[i].first(tag).and_then(|g| g.str("printer-state-message"));
    assert_eq!(
        message(3, OPERATION),
        Some("Out of paper"),
        "Laser stops taking jobs with its own state message"
    );
    assert_eq!(
        message(7, PRINTER),
        Some("Out of paper"),
        "Laser gets its state message back once it takes jobs"
    );
}

#[test]
fn a_queue_holding_a_failed_document_is_not_renamed() {
    let cupsd = FakeCupsd::start(|r| match request_line(r).as_str() {
        "aborted jobs of Laser" => ok()
            .add(JOB, "job-id", vec![Value::Int(4)])
            .add(JOB, "job-state", vec![Value::Enum(8)])
            .add(JOB, "job-preserved", vec![Value::Bool(true)]),
        _ => ok(),
    });
    let s = laser_with_jobs(PrinterState::Idle, true);
    assert_eq!(
        rename(&cupsd.client(), "Laser", "Office", None, &s),
        Err(Error::Refused(
            "Laser can be renamed once the documents that failed on it are restarted or canceled."
                .into()
        ))
    );
    assert_eq!(cupsd.requests(), ["aborted jobs of Laser"]);
}

#[test]
fn only_not_found_reads_as_an_empty_list() {
    let read = |reply: Option<u16>, op: u16| {
        let cupsd = FakeCupsd::start(move |r| match reply {
            _ if r.status != op => Some(ok()),
            Some(status) => Some(refused(status)),
            None => None,
        });
        let c = cupsd.client();
        match op {
            CUPS_GET_PPDS => ppds(&c).map(|p| p.is_empty()),
            _ => snapshot(&c).map(|s| s.running && s.printers.is_empty() && s.jobs.is_empty()),
        }
    };
    for op in [CUPS_GET_PRINTERS, CUPS_GET_PPDS, CUPS_GET_DEFAULT, GET_JOBS] {
        assert_eq!(read(Some(NOT_FOUND), op), Ok(true), "0x{op:04x}");
        assert!(matches!(read(None, op), Err(Error::NoAnswer(_))), "0x{op:04x} without a reply");
    }
    for op in [CUPS_GET_PRINTERS, CUPS_GET_PPDS, CUPS_GET_DEFAULT] {
        assert!(matches!(read(Some(0x0500), op), Err(Error::Refused(_))));
    }
    assert_eq!(
        read(Some(0x0500), GET_JOBS),
        Ok(true),
        "a cupsd that lists no jobs still shows its printers"
    );
}

#[test]
fn cancelling_all_through_the_helper_fails_when_the_documents_cannot_be_listed() {
    let cancel = |listed: fn() -> Request| {
        let cupsd = FakeCupsd::start(move |r| match request_line(r).as_str() {
            "not-completed jobs of Laser" => listed(),
            "aborted jobs of Laser" => ok(),
            _ => refused(FORBIDDEN),
        });
        let h = Arc::new(pkhelper::fake::Fake::installed());
        let mut c = cupsd.client();
        c.helper = h.clone();
        (cancel_all(&c, "Laser"), h.calls())
    };
    assert_eq!(
        cancel(|| ok().add(JOB, "job-id", vec![Value::Int(5)])),
        (Ok(()), vec![Call::JobCancelPurge(5, false)])
    );
    assert_eq!(cancel(|| refused(0x0500)), (Err(Error::Refused("Refused.".into())), Vec::new()));
}

#[test]
fn a_rename_changes_nothing_when_the_driver_file_the_defaults_or_lpoptions_do_not_read() {
    use std::sync::atomic::{AtomicBool, Ordering};
    const NO_PPD: Option<&str> = Some("HTTP/1.1 404 Not Found\r\n\r\n");
    const FAILS: Option<&str> = Some("HTTP/1.1 500 Internal Server Error\r\n\r\n");
    const OWN: &[u8] = b"Default Inkjet\n";
    const LATIN1: &[u8] = b"Default Laser note=\xe9\n";
    let s = laser_with_jobs(PrinterState::Idle, true);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lpoptions");
    for (ppd, unread_defaults, lpoptions, adds) in [
        (None, false, OWN, false),
        (FAILS, false, OWN, false),
        (NO_PPD, true, OWN, false),
        (NO_PPD, false, LATIN1, false),
        (NO_PPD, false, OWN, true),
    ] {
        std::fs::write(&path, lpoptions).unwrap();
        // The defaults are the first read of Laser.
        let unread = AtomicBool::new(unread_defaults);
        let cupsd = FakeCupsd::with_ppd(
            move || ppd,
            move |r| match request_line(r).as_str() {
                "add Office" => refused(0x0400),
                "read Laser" if unread.swap(false, Ordering::SeqCst) => refused(0x0500),
                _ => ok(),
            },
        );
        let case = format!("{ppd:?}, defaults unread: {unread_defaults}, {lpoptions:?}");
        assert!(rename_in(&cupsd.client(), "Laser", "Office", None, &s, &path).is_err());
        let requests = cupsd.requests();
        assert_eq!(requests.contains(&"add Office".into()), adds, "{case}");
        assert!(!requests.contains(&"delete Laser".into()), "{case}");
        assert_eq!(std::fs::read(&path).unwrap(), lpoptions, "{case}");
    }
}

#[test]
fn a_rename_moves_the_server_s_default_and_the_account_s_own_each_only_when_it_named_the_queue() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lpoptions");
    for (server, own, own_after) in [
        ("Laser", "Default Inkjet\n", "Default Inkjet\n"),
        ("Inkjet", "Default Laser\n", "Default Office\n"),
    ] {
        std::fs::write(&path, own).unwrap();
        let cupsd = FakeCupsd::start(|_| ok());
        let s = Snapshot {
            server_default: Some(server.into()),
            ..laser_with_jobs(PrinterState::Idle, true)
        };
        assert_eq!(rename_in(&cupsd.client(), "Laser", "Office", None, &s, &path), Ok(()));
        let requests = cupsd.requests();
        assert_eq!(
            requests.contains(&"default Office".into()),
            server == "Laser",
            "{server}: {requests:?}"
        );
        assert_eq!(requests.last().map(String::as_str), Some("delete Laser"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), own_after);
    }
}

#[test]
fn setting_the_default_keeps_an_lpoptions_it_cannot_read_and_a_link_to_one() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lpoptions");
    let cupsd = FakeCupsd::start(|_| refused(FORBIDDEN));
    let set = || set_default_in(&cupsd.client(), "Laser", &path);

    let latin1 = b"Dest Laser note=\xe9\n";
    std::fs::write(&path, latin1).unwrap();
    assert!(matches!(set(), Err(Error::Refused(_))));
    assert_eq!(std::fs::read(&path).unwrap(), latin1);
    assert!(cupsd.requests().is_empty());
    std::fs::remove_file(&path).unwrap();

    let real = dir.path().join("dotfiles-lpoptions");
    std::fs::write(&real, "Dest Other media=a4\n").unwrap();
    std::os::unix::fs::symlink(&real, &path).unwrap();
    assert_eq!(set(), Ok(()));
    assert!(path.is_symlink());
    assert_eq!(std::fs::read_to_string(&real).unwrap(), "Default Laser\nDest Other media=a4\n");
}

#[test]
fn a_rename_goes_by_what_cupsd_answers_to_its_steps() {
    let accepts = ok().add(PRINTER, "printer-is-accepting-jobs", vec![Value::Bool(true)]);
    let failed = ok()
        .add(JOB, "job-id", vec![Value::Int(5)])
        .add(JOB, "job-state", vec![Value::Enum(8)])
        .add(JOB, "job-preserved", vec![Value::Bool(true)]);
    let moved = [
        "read Laser",
        "classes",
        "add Office",
        "reject Laser",
        "move Laser to Office",
        "not-completed jobs of Laser",
        "aborted jobs of Laser",
    ];
    let keeps = "Laser can be renamed once the documents that failed on it are restarted or \
                 canceled.";
    for (case, step, answer, accepting, result, then) in [
        ("it takes jobs", "read Laser", accepts, false, Ok(()), &["delete Laser"][..]),
        (
            "a job fails meanwhile",
            "aborted jobs of Laser",
            failed,
            true,
            Err(Error::Refused(keeps.into())),
            &[
                "accept Laser",
                "move Office to Laser",
                "not-completed jobs of Office",
                "aborted jobs of Office",
                "delete Office",
            ],
        ),
        (
            "the old queue stays",
            "delete Laser",
            refused(0x0400),
            true,
            Err(Error::Refused("Refused.".into())),
            &["delete Laser", "accept Laser"],
        ),
    ] {
        let cupsd = FakeCupsd::start(move |r| match request_line(r) == step {
            true => answer.clone(),
            false => ok(),
        });
        let s = laser_with_jobs(PrinterState::Idle, accepting);
        let renamed = renamed_by_peer(&cupsd, &s, None);
        assert_eq!(renamed, result, "{case}");
        assert_eq!(cupsd.requests(), [&moved, then].concat(), "{case}");
    }
}

#[test]
fn a_dropped_file_prints_under_its_name_with_its_bytes_and_cupsd_picking_the_type() {
    let dir = std::env::temp_dir().join(format!("reprise-print-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("Report.txt");
    std::fs::write(&path, b"three\nlines\nhere\n").unwrap();
    let cupsd = FakeCupsd::start(|_| ok());
    let opened = repriseapp::print::cups::document(&path);
    std::fs::remove_dir_all(&dir).ok();
    let file = opened.expect("a regular file opens");
    let r = print_document(&cupsd.client(), "Laser", &path, file);
    let sent = cupsd.sent(PRINT_JOB);
    let op = sent.first(OPERATION).expect("operation attributes");
    assert_eq!(r, Ok(0));
    assert_eq!(op.str("job-name"), Some("Report.txt"));
    assert_eq!(op.str("document-format"), Some("application/octet-stream"));
    assert!(cupsd.last.lock().unwrap().ends_with(b"three\nlines\nhere\n"));
}

/// A FIFO named `name` in a fresh folder under the temp dir, and that folder.
pub(crate) fn fifo(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!("reprise-fifo-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    reprisebus::testbus::mkfifo(&path);
    (dir, path)
}

#[test]
fn a_rename_through_the_helper_makes_the_new_queue_in_the_old_one_s_state_then_moves_its_jobs() {
    let mut s = laser_with_jobs(PrinterState::Stopped, true);
    s.printers[0].info = "Laser printer".into();
    s.printers[0].shared = true;
    s.printers[0].device_uri = "ipp://lab/ipp/print".into();
    s.server_default = Some("Laser".into());
    let attr = |name: &str, values: Vec<Value>| ipp::Attr { name: name.into(), values };
    let settings = ipp::Group {
        tag: PRINTER,
        attrs: vec![
            attr("printer-state-message", vec![Value::text("Out of paper")]),
            attr("requesting-user-name-allowed", vec![Value::name("ann"), Value::name("@staff")]),
            attr("job-quota-period", vec![Value::Int(0)]),
            attr("printer-is-accepting-jobs", vec![Value::Bool(true)]),
            attr("print-quality-default", vec![Value::Enum(5)]),
        ],
    };
    let taken = Taken {
        ppd: Some(b"*PPD-Adobe".to_vec()),
        settings,
        classes: vec![("Pool".into(), Vec::new())],
    };
    let verbs = pkexec_rename_verbs("Laser", "Office", None, &s, &taken).expect("verbs");
    let line: Vec<String> = verbs.iter().flat_map(Verb::args).collect();
    assert_eq!(
        line.join("|"),
        "add|Office|ipp://lab/ipp/print|stdin|Laser printer|\
         |share|Office|true\
         |join-class|Office|Pool\
         |queue-default|Office|print-quality|5\
         |queue-setting|Office|requesting-user-name-allowed|ann,@staff\
         |queue-setting|Office|job-quota-period|0\
         |disable|Office|reject|Laser|move-jobs|Laser|Office|default|Office|delete|Laser",
        "the state message stays behind; old goes last"
    );
    let typed = DeviceUri("smb://u:p@server/q".into());
    assert!(
        matches!(
            pkexec_rename_verbs("Laser", "Office", Some(&typed), &s, &taken),
            Err(Error::Refused(_))
        ),
        "an address with a password never reaches a command line"
    );
    let undo: Vec<String> =
        pkexec_rename_undo("Laser", "Office", &verbs).iter().flat_map(Verb::args).collect();
    assert_eq!(
        undo.join("|"),
        "accept|Laser|move-jobs|Office|Laser|default|Laser|delete|Office",
        "a failed rename leaves the old queue as it was"
    );
    s.jobs.clear();
    let verbs = pkexec_rename_verbs("Laser", "Office", None, &s, &taken);
    assert!(
        (verbs.expect("verbs")).contains(&Verb::MoveJobs("Laser".into(), "Office".into())),
        "a document sent while the password is asked moves along"
    );
    s.printers[0].device_uri = "file:/dev/null".into();
    assert!(
        matches!(pkexec_rename_verbs("Laser", "Office", None, &s, &taken), Err(Error::Refused(_))),
        "a queue writing a file is not remade as root"
    );
}

#[test]
fn a_failed_rename_of_a_rejecting_queue_without_jobs_only_drops_the_new_one() {
    let verbs = [
        Verb::Add {
            name: "Office".into(),
            uri: "ipp://lab/ipp/print".into(),
            driver: HelperDriver::Raw,
            info: String::new(),
            location: String::new(),
        },
        Verb::Reject("Office".into()),
        Verb::Delete("Laser".into()),
    ];
    assert_eq!(pkexec_rename_undo("Laser", "Office", &verbs), [Verb::Delete("Office".into())]);
}
