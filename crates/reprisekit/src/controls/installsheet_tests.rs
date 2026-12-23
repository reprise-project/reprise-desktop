use super::*;
use crate::access::accesskit::Role;
use crate::interface::Interface;
use crate::interfaces;
use crate::theme::{FontConfig, Theme};

fn rend() -> (TextRenderer, u32) {
    let text = TextRenderer::load(&FontConfig::default());
    (text, Theme::default().fonts.size_px)
}

fn sheet(stage: Stage) -> Sheet {
    let mut icon = Canvas::new(32, 32);
    icon.fill_rect(
        Rect::new(4, 4, 24, 24),
        crate::theme::Color::rgb(52, 120, 200),
    );
    Sheet {
        verb: Verb::Uninstall,
        name: "Foot".into(),
        icon: Some(icon),
        facts: vec![
            ("Package:".into(), "foot".into()),
            ("Version:".into(), "1.28.0-2".into()),
            ("Size:".into(), "812 KB".into()),
            ("Source:".into(), "CachyOS packages".into()),
        ],
        note: "Uninstalling it also removes foot-terminfo.".into(),
        note_lines: NOTE_LINES,
        stage,
        installed: Installed::No,
        shield: false,
        only_me: None,
        settings: None,
        run: false,
        clean_up: false,
        open: None,
        save_first: false,
        runs_on: false,
    }
}

/// [`sheet`] installing a package file whose version 1.28.0-2 is installed.
fn reinstalling() -> Sheet {
    Sheet {
        verb: Verb::Install,
        note: String::new(),
        installed: Installed::Same("1.28.0-2".into()),
        ..sheet(Stage::Asking { ready: true })
    }
}

const REFUSAL: &str = "Uninstalling it would remove glibc, pacman (needed by the system) and \
                       reprise (part of Reprise).";

fn running(cancellable: bool) -> Stage {
    Stage::Running {
        fraction: Some(0.4),
        doing: "Removing foot".into(),
        cancellable,
    }
}

fn buttons(f: &Form) -> Vec<(&'static str, bool)> {
    f.items
        .iter()
        .filter_map(|i| match i.control {
            Control::Button { enabled, .. } => Some((i.id, enabled)),
            _ => None,
        })
        .collect()
}

fn lines(f: &Form, id: &str) -> Vec<String> {
    match &f.item(id).map(|i| &i.control) {
        Some(Control::Lines(l)) => l.clone(),
        Some(Control::Label { text, .. }) => vec![text.clone()],
        other => panic!("{id} is {other:?}"),
    }
}

#[test]
fn the_sheet_lays_out_on_its_grid_and_keeps_its_size_through_the_stages() {
    let (text, px) = rend();
    let s = sheet(Stage::Asking { ready: true });
    let (w, h) = client(&s);
    assert_eq!((w, h), (400, 52 + 4 * 16 + 8 + 52 + 14 + 23 + 12));
    let f = form(&s, &text, px, TextUnits::ONE);
    let r = |f: &Form, id: &str| f.item(id).expect("the item exists").rect;
    assert_eq!((r(&f, "icon").x, r(&f, "icon").y), (12, 12));
    assert_eq!((r(&f, HEAD).x, r(&f, HEAD).y), (56, 14));
    assert_eq!((r(&f, "fact1").x, r(&f, "fact1").y), (56, 68));
    assert_eq!((r(&f, "value1").x, r(&f, "value1").y), (120, 68));
    let (act, cancel) = (r(&f, ACT), r(&f, CANCEL));
    assert_eq!((cancel.right(), cancel.bottom()), (w - 12, h - 12));
    assert_eq!(act.right() + 6, cancel.x);
    for stage in [
        Stage::Reading,
        running(true),
        Stage::Done,
        Stage::Failed("x".into()),
        Stage::Refused,
    ] {
        assert_eq!(client(&sheet(stage.clone())), (w, h), "{stage:?}");
    }
    let done = form(&sheet(Stage::Done), &text, px, TextUnits::ONE);
    assert_eq!(r(&done, CLOSE), cancel, "Close takes Cancel's place");
}

#[test]
fn each_stage_says_where_it_stands_and_offers_its_buttons() {
    let (text, px) = rend();
    let f = |stage| form(&sheet(stage), &text, px, TextUnits::ONE);
    let reading = f(Stage::Reading);
    assert_eq!(lines(&reading, HEAD), ["Looking up Foot..."]);
    assert_eq!(buttons(&reading), [(ACT, false), (CANCEL, true)]);
    let asking = f(Stage::Asking { ready: true });
    assert_eq!(lines(&asking, HEAD), ["Do you want to uninstall Foot?"]);
    assert_eq!(
        lines(&asking, NOTE),
        ["Uninstalling it also removes foot-terminfo."]
    );
    assert_eq!(buttons(&asking), [(ACT, true), (CANCEL, true)]);
    assert_eq!(
        buttons(&f(Stage::Asking { ready: false })),
        [(ACT, false), (CANCEL, true)]
    );
    let run = f(running(false));
    assert_eq!(lines(&run, HEAD), ["Uninstalling Foot..."]);
    assert_eq!(lines(&run, DOING), ["Removing foot"]);
    assert_eq!(buttons(&run), [(ACT, false), (CANCEL, false)]);
    let failed = f(Stage::Failed("Failed to obtain authentication.".into()));
    assert_eq!(lines(&failed, HEAD), ["Foot was not uninstalled."]);
    assert_eq!(lines(&failed, NOTE), ["Failed to obtain authentication."]);
    assert_eq!(buttons(&failed), [(CLOSE, true)]);
    let mut refused = sheet(Stage::Refused);
    refused.note = REFUSAL.into();
    let refused = form(&refused, &text, px, TextUnits::ONE);
    assert_eq!(lines(&refused, HEAD), ["Reprise cannot uninstall Foot."]);
    assert_eq!(lines(&refused, NOTE).join(" "), REFUSAL);
    assert_eq!(buttons(&refused), [(CLOSE, true)]);
    assert_eq!(refused.focus().map(|i| refused.items[i].id), Some(CLOSE));
    let mut install = sheet(Stage::Done);
    install.verb = Verb::Install;
    let done = form(&install, &text, px, TextUnits::ONE);
    assert_eq!(lines(&done, HEAD), ["Foot was installed."]);
    assert_eq!(install.title(), "Install Software");
}

#[test]
fn installing_a_package_file_says_what_is_installed_of_it() {
    let (text, px) = rend();
    let f = |s: &Sheet| form(s, &text, px, TextUnits::ONE);
    let act = |f: &Form| match &f.item(ACT).expect("the button").control {
        Control::Button { label, .. } => label.clone(),
        other => panic!("{other:?}"),
    };
    let same = f(&reinstalling());
    assert_eq!(
        lines(&same, HEAD).join(" "),
        "Foot 1.28.0-2 is already installed. Do you want to reinstall it?"
    );
    assert_eq!(act(&same), "&Reinstall");
    let update = Sheet {
        installed: Installed::Update {
            from: "1.27.0-1".into(),
            to: "1.28.0-2".into(),
        },
        ..reinstalling()
    };
    let update = f(&update);
    assert_eq!(
        lines(&update, HEAD).join(" "),
        "Do you want to update Foot from 1.27.0-1 to 1.28.0-2?"
    );
    assert_eq!(act(&update), "&Install");
    let downgrade = Sheet {
        installed: Installed::Downgrade {
            from: "1.29.0-1".into(),
            to: "1.28.0-2".into(),
        },
        ..reinstalling()
    };
    assert_eq!(
        lines(&f(&downgrade), HEAD).join(" "),
        "Do you want to replace Foot 1.29.0-1 with the older version 1.28.0-2?"
    );
    let new = Sheet {
        installed: Installed::No,
        ..reinstalling()
    };
    assert_eq!(lines(&f(&new), HEAD), ["Do you want to install Foot?"]);
}

#[test]
fn a_long_note_shows_its_first_lines_and_ends_in_an_ellipsis() {
    let (text, px) = rend();
    let raw = "error: failed to prepare transaction (could not satisfy dependencies)\n".repeat(200);
    let mut refused = sheet(Stage::Refused);
    refused.note = raw;
    let note = lines(&form(&refused, &text, px, TextUnits::ONE), NOTE);
    assert_eq!(note.len(), NOTE_LINES);
    assert!(note[0].starts_with("error: failed"), "{note:?}");
    assert!(
        note[NOTE_LINES - 1].ends_with("..."),
        "{note:?} ends in ..."
    );
}

#[test]
fn a_sheet_with_room_for_its_note_grows_and_keeps_that_size() {
    let (text, px) = rend();
    let mut s = sheet(Stage::Asking { ready: true });
    let (w, h) = client(&s);
    s.make_room(&text, px, TextUnits::ONE);
    assert_eq!(client(&s), (w, h), "a short note needs no more");
    s.note = "Uninstalling it also removes a program that needs it. ".repeat(6);
    s.make_room(&text, px, TextUnits::ONE);
    let grown = client(&s);
    let f = form(&s, &text, px, TextUnits::ONE);
    let note = f.item(NOTE).expect("the note").rect;
    let cancel = f.item(CANCEL).expect("Cancel").rect;
    assert!(shows_whole(&s, &f, "removes") && grown.1 > h);
    assert!(note.bottom() <= cancel.y && cancel.bottom() == grown.1 - 12);
    s.note = "Kept.".into();
    s.make_room(&text, px, TextUnits::ONE);
    assert_eq!(client(&s), grown, "it never shrinks");
    s.note = "word ".repeat(2000);
    s.make_room(&text, px, TextUnits::ONE);
    assert_eq!(s.note_lines, MOST_NOTE_LINES);
}

#[test]
fn a_word_shows_whole_only_where_no_row_or_note_with_it_is_cut() {
    let (text, px) = rend();
    let host = format!("dl.example.org.{}.example.net", "x".repeat(60));
    let shows = |s: &Sheet, word: &str| {
        let f = form(s, &text, px, TextUnits::ONE);
        shows_whole(s, &f, word)
    };
    let mut s = sheet(Stage::Asking { ready: true });
    s.note = "It comes from dl.example.org & stays. ".repeat(2);
    assert!(
        shows(&s, "dl.example.org"),
        "a wrapped note is not a cut one"
    );
    s.facts[3].1 = host.clone();
    assert!(!shows(&s, &host), "the row is cut");
    assert!(shows(&s, "CachyOS"), "a word it does not hold");
    s.facts[3].1 = "CachyOS packages".into();
    s.note = format!("{} {host}", "word ".repeat(40));
    assert!(!shows(&s, &host), "the note is cut");
}

#[test]
fn the_question_and_the_note_show_an_ampersand_once() {
    let (text, px) = rend();
    let s = Sheet {
        name: "Q&A".into(),
        note: "It needs R&D.".into(),
        ..sheet(Stage::Asking { ready: true })
    };
    let f = form(&s, &text, px, TextUnits::ONE);
    assert_eq!(lines(&f, HEAD), ["Do you want to uninstall Q&A?"]);
    assert_eq!(lines(&f, NOTE), ["It needs R&D."]);
    assert!(shows_whole(&s, &f, "R&D"));
}

/// Enter presses Cancel while asking, so only the Install or Uninstall button goes ahead; once it
/// ended every way out closes.
#[test]
fn enter_never_goes_ahead_and_the_focus_rests_on_the_way_out() {
    let (text, px) = rend();
    let asking = sheet(Stage::Asking { ready: true });
    let f = form(&asking, &text, px, TextUnits::ONE);
    assert!(f.is_consent());
    assert_eq!(f.focus().map(|i| f.items[i].id), Some(CANCEL));
    assert_eq!(f.default_button().map(|i| f.items[i].id), Some(CANCEL));
    assert_eq!(asking.choice(&Event::Pressed(ACT)), Some(Choice::Go));
    assert_eq!(asking.choice(&Event::Default), Some(Choice::Cancel));
    assert_eq!(asking.choice(&Event::Cancel), Some(Choice::Cancel));
    assert_eq!(asking.choice(&Event::Redraw), None);
    let done = sheet(Stage::Done);
    let f = form(&done, &text, px, TextUnits::ONE);
    assert_eq!(f.focus().map(|i| f.items[i].id), Some(CLOSE));
    for ev in [Event::Default, Event::Cancel, Event::Pressed(CLOSE)] {
        assert_eq!(done.choice(&ev), Some(Choice::Close), "{ev:?}");
    }
}

#[test]
fn a_sheet_whose_work_goes_on_without_it_closes_while_it_runs() {
    let (text, px) = rend();
    let s = Sheet {
        runs_on: true,
        ..sheet(running(false))
    };
    let f = form(&s, &text, px, TextUnits::ONE);
    assert_eq!(buttons(&f), [(CLOSE, true)]);
    assert_eq!(s.choice(&Event::Cancel), Some(Choice::Close));
    let asking = Sheet {
        stage: Stage::Asking { ready: true },
        ..s
    };
    assert_eq!(asking.choice(&Event::Cancel), Some(Choice::Cancel));
}

#[test]
fn a_running_sheet_reads_its_progress_out() {
    let (text, px) = rend();
    let s = sheet(running(true));
    let f = form(&s, &text, px, TextUnits::ONE);
    let mut tree = Tree::window("", client(&s));
    let focus = access(&f, &mut tree, &text, px);
    assert!(focus.is_some());
    let bars: Vec<_> = tree
        .nodes()
        .filter(|(_, n)| n.role() == Role::ProgressIndicator)
        .map(|(_, n)| (n.numeric_value(), n.max_numeric_value()))
        .collect();
    assert_eq!(bars, [(Some(400.0), Some(1000.0))], "one bar, 40% along");
}

use crate::pins::fnv;

/// `s` in `look` at `scale`.
fn drawn(s: &Sheet, look: &Theme, scale: i32) -> Canvas {
    let theme = look.scaled(scale);
    let text = TextRenderer::load(&theme.fonts);
    let px = theme.fonts.size_px;
    let f = form(s, &text, px, TextUnits::ONE);
    let (w, h) = client(s);
    let mut c = Canvas::new((w * scale) as u32, (h * scale) as u32);
    draw(&mut c, &text, &theme.paint(), &f, px);
    c
}

fn looks() -> Vec<(String, Theme)> {
    let mut out = vec![
        ("Classic".to_string(), Theme::default()),
        (
            "Blue".to_string(),
            interfaces::blue_theme(crate::blue::Variant::ALL[0]),
        ),
    ];
    for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
        let g = crate::glass::Settings {
            mode,
            ..Default::default()
        };
        let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        out.push((format!("Glass {mode:?}"), t));
    }
    out
}

#[test]
fn the_sheet_pins_its_pixels_in_every_stage_and_look() {
    crate::pins::fonts();
    let stages = [
        ("reading", Stage::Reading),
        ("asking", Stage::Asking { ready: true }),
        ("unready", Stage::Asking { ready: false }),
        ("running", running(true)),
        ("uncancellable", running(false)),
        ("done", Stage::Done),
        (
            "failed",
            Stage::Failed("Failed to obtain authentication.".into()),
        ),
        ("refused", Stage::Refused),
    ];
    let mut got = Vec::new();
    for (look, base) in looks() {
        for (name, stage) in &stages {
            let mut s = sheet(stage.clone());
            match stage {
                Stage::Refused => s.note = REFUSAL.into(),
                Stage::Asking { ready: false } => {
                    s.note = "Uninstalling a program from the system's packages needs \
                              PackageKit."
                        .into();
                }
                _ => {}
            }
            for scale in [1, 2] {
                let c = drawn(&s, &base, scale);
                got.push((format!("{look} {name} {scale}"), fnv(&c)));
            }
        }
        for scale in [1, 2] {
            let c = drawn(&reinstalling(), &base, scale);
            got.push((format!("{look} reinstall {scale}"), fnv(&c)));
        }
    }
    crate::pins::check("installsheet", &got);
}

#[test]
fn a_shielded_act_button_widens_for_its_shield_and_reads_it_out() {
    let (text, px) = rend();
    let u = TextUnits::ONE;
    for (s, label) in [
        (reinstalling(), "Reinstall"),
        (sheet(Stage::Asking { ready: true }), "Uninstall"),
    ] {
        let s = Sheet { shield: true, ..s };
        let f = form(&s, &text, px, u);
        let (act, cancel) = (f.item(ACT).expect("act"), f.item(CANCEL).expect("Cancel"));
        assert!(act.shield, "{label} wears the shield");
        assert!(!cancel.shield);
        let need = text.measure(label, false, px) + 2 * BUTTON_PAD + SHIELD_LEAD;
        assert!(
            act.rect.width >= need,
            "{label}: {} holds {need}",
            act.rect.width
        );
        assert_eq!(act.rect.right() + BUTTON_GAP, cancel.rect.x);
        let mut tree = Tree::window("", client(&s));
        access(&f, &mut tree, &text, px);
        let described: Vec<_> = (tree.nodes())
            .filter(|(_, n)| n.role() == Role::Button && n.description().is_some())
            .map(|(_, n)| n.description().map(str::to_string))
            .collect();
        assert_eq!(
            described,
            [Some("Needs an administrator's password".to_string())]
        );
    }
}

#[test]
fn only_for_me_shows_left_of_the_buttons_while_the_sheet_waits_for_the_answer() {
    let (text, px) = rend();
    let s = |stage| Sheet {
        only_me: Some(true),
        shield: true,
        ..sheet(stage)
    };
    let asking = form(&s(Stage::Asking { ready: true }), &text, px, TextUnits::ONE);
    assert_eq!(asking.checked(ONLY_ME), Some(true));
    let label = text.measure("Only for me", false, px);
    let (check, act) = (
        asking.item(ONLY_ME).unwrap().rect,
        asking.item(ACT).unwrap().rect,
    );
    assert!(check.right() + label + 8 < act.x, "clear of Install");
    assert_eq!(asking.focus().map(|i| asking.items[i].id), Some(CANCEL));
    for stage in [
        Stage::Asking { ready: false },
        running(true),
        Stage::Done,
        Stage::Refused,
    ] {
        let f = form(&s(stage.clone()), &text, px, TextUnits::ONE);
        assert!(f.item(ONLY_ME).is_none(), "{stage:?}");
    }
}

#[test]
fn run_stands_beside_close_once_a_program_is_installed_and_is_never_the_default() {
    let (text, px) = rend();
    let s = |stage| Sheet {
        run: true,
        ..sheet(stage)
    };
    let done = s(Stage::Done);
    let f = form(&done, &text, px, TextUnits::ONE);
    assert_eq!(buttons(&f), [(RUN, true), (CLOSE, true)]);
    let rect = |id: &str| f.item(id).unwrap().rect;
    assert_eq!(rect(RUN).right() + BUTTON_GAP, rect(CLOSE).x);
    assert_eq!(f.focus().map(|i| f.items[i].id), Some(CLOSE));
    assert_eq!(done.choice(&Event::Pressed(RUN)), Some(Choice::Run));
    assert_eq!(done.choice(&Event::Default), Some(Choice::Close));
    for stage in [Stage::Reading, running(true), Stage::Failed("x".into())] {
        let f = form(&s(stage.clone()), &text, px, TextUnits::ONE);
        assert!(f.item(RUN).is_none(), "{stage:?}");
    }
}

#[test]
fn clean_up_stands_beside_close_once_a_program_is_uninstalled_and_is_never_the_default() {
    let (text, px) = rend();
    let s = |stage| Sheet {
        clean_up: true,
        ..sheet(stage)
    };
    let done = s(Stage::Done);
    let f = form(&done, &text, px, TextUnits::ONE);
    assert_eq!(buttons(&f), [(CLEAN_UP, true), (CLOSE, true)]);
    let rect = |id: &str| f.item(id).unwrap().rect;
    assert_eq!(rect(CLEAN_UP).right() + BUTTON_GAP, rect(CLOSE).x);
    assert_eq!(f.focus().map(|i| f.items[i].id), Some(CLOSE));
    let pressed = done.choice(&Event::Pressed(CLEAN_UP));
    assert_eq!(pressed, Some(Choice::CleanUp));
    let f = form(&s(running(true)), &text, px, TextUnits::ONE);
    assert!(f.item(CLEAN_UP).is_none());
}

#[test]
fn the_question_says_when_the_program_to_uninstall_is_open() {
    let (text, px) = rend();
    let s = |stage| Sheet {
        open: Some("Foot Server".into()),
        ..sheet(stage)
    };
    let asking = s(Stage::Asking { ready: true });
    let f = form(&asking, &text, px, TextUnits::ONE);
    assert_eq!(lines(&f, HEAD), ["Do you want to uninstall Foot?"]);
    assert_eq!(lines(&f, OPEN), ["Still open, and stays open: Foot Server"]);
    let closed = Sheet {
        open: None,
        ..asking.clone()
    };
    assert_ne!(asking.question(), closed.question());
    for stage in [Stage::Asking { ready: false }, Stage::Done] {
        let f = form(&s(stage), &text, px, TextUnits::ONE);
        assert!(f.item(OPEN).is_none());
    }
    let snap = Sheet {
        save_first: true,
        ..asking
    };
    let f = form(&snap, &text, px, TextUnits::ONE);
    let said = ["Still open. Save your work first: Foot Server"];
    assert_eq!(lines(&f, OPEN), said);
}

#[test]
fn its_settings_too_shows_while_asking_and_greys_while_the_program_is_open() {
    let (text, px) = rend();
    let s = |stage| Sheet {
        settings: Some(true),
        shield: true,
        ..sheet(stage)
    };
    let asking = s(Stage::Asking { ready: true });
    let f = form(&asking, &text, px, TextUnits::ONE);
    assert_eq!(f.checked(SETTINGS), Some(true));
    assert!(f.can_focus(SETTINGS));
    let open = Sheet {
        open: Some("Foot Server".into()),
        ..asking
    };
    let f = form(&open, &text, px, TextUnits::ONE);
    assert!(!f.can_focus(SETTINGS));
    for stage in [Stage::Asking { ready: false }, Stage::Done, Stage::Refused] {
        let f = form(&s(stage), &text, px, TextUnits::ONE);
        assert!(f.item(SETTINGS).is_none());
    }
}

#[test]
fn a_long_name_does_not_hide_that_the_program_is_open() {
    let (text, px) = rend();
    let long = "A Program With a Name of Many Words ".repeat(5);
    let s = Sheet {
        name: long.clone(),
        open: Some(long),
        ..sheet(Stage::Asking { ready: true })
    };
    let f = form(&s, &text, px, TextUnits::ONE);
    assert_eq!(lines(&f, HEAD).len(), 1);
    let [open] = &lines(&f, OPEN)[..] else {
        panic!("one line")
    };
    assert!(open.starts_with("Still open, and stays open: A Program"));
    let head = f.item(HEAD).unwrap().rect;
    let open = f.item(OPEN).unwrap().rect;
    assert!(head.bottom() <= open.y && open.bottom() <= FACTS_Y);
}

#[test]
fn the_page_with_run_pins_its_pixels_in_every_look() {
    crate::pins::fonts();
    let s = Sheet {
        verb: Verb::Install,
        note: "It is in Start under Accessories.".into(),
        run: true,
        ..sheet(Stage::Done)
    };
    let mut got = Vec::new();
    for (look, base) in interfaces::every_look() {
        for scale in [1, 2] {
            got.push((format!("{look} {scale}"), fnv(&drawn(&s, &base, scale))));
        }
    }
    crate::pins::check("installsheet_run", &got);
}

#[test]
fn an_open_programs_question_and_the_page_with_clean_up_pin_their_pixels_in_every_look() {
    crate::pins::fonts();
    let open = Sheet {
        open: Some("Foot Server".into()),
        ..sheet(Stage::Asking { ready: true })
    };
    let clean_up = Sheet {
        clean_up: true,
        ..sheet(Stage::Done)
    };
    let settings = Sheet {
        settings: Some(true),
        shield: true,
        ..sheet(Stage::Asking { ready: true })
    };
    let states = [
        ("open", &open),
        ("clean up", &clean_up),
        ("settings", &settings),
    ];
    let mut got = Vec::new();
    for (look, base) in interfaces::every_look() {
        for scale in [1, 2] {
            for (state, s) in states {
                got.push((
                    format!("{look} {state} {scale}"),
                    fnv(&drawn(s, &base, scale)),
                ));
            }
        }
    }
    crate::pins::check("installsheet_uninstall", &got);
}

#[test]
fn a_shielded_sheet_pins_its_pixels_in_every_look() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (look, base) in interfaces::every_look() {
        for (name, s) in [
            ("reinstall", reinstalling()),
            ("uninstall", sheet(Stage::Asking { ready: true })),
            ("reading", sheet(Stage::Reading)),
        ] {
            let s = Sheet { shield: true, ..s };
            let one = TextRenderer::load(&base.fonts);
            let f = form(&s, &one, base.fonts.size_px, TextUnits::ONE);
            for scale in [1, 2] {
                let theme = base.scaled(scale);
                let text = TextRenderer::load(&theme.fonts);
                let px = theme.fonts.size_px;
                let (w, h) = client(&s);
                let mut c = Canvas::new((w * scale) as u32, (h * scale) as u32);
                draw(&mut c, &text, &theme.paint(), &f, px);
                got.push((format!("{look} {name} {scale}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("installsheet_shield", &got);
}

#[test]
fn the_bar_fills_its_share_and_shows_only_while_running() {
    let (text, px) = rend();
    let theme = Theme::default();
    let drawn = |stage: Stage| {
        let s = sheet(stage);
        let f = form(&s, &text, px, TextUnits::ONE);
        let (w, h) = client(&s);
        let mut c = Canvas::new(w as u32, h as u32);
        draw(&mut c, &text, &theme.paint(), &f, px);
        (c, bar_rect(&s))
    };
    let (c, bar) = drawn(running(true));
    let chunk = theme.colors.hilight.argb();
    let mid = bar.y + bar.height / 2;
    let at = |frac: f64| c.get(bar.x + (bar.width as f64 * frac) as i32, mid);
    assert_eq!(at(0.2), chunk, "the first 40% is filled");
    assert_ne!(at(0.8), chunk, "the rest is not");
    let (c, bar) = drawn(Stage::Asking { ready: true });
    let row = |y| (bar.x..bar.right()).any(|x| c.get(x, y) == chunk);
    assert!(!row(mid), "no bar while asking");
}

#[test]
fn a_cut_value_doing_row_and_note_keep_the_language_of_their_whole_text() {
    use crate::fontfallback::Lang::Ja;
    let text = TextRenderer::cjk_stub(9, 12);
    let long = format!("漢字{}の", "a".repeat(200));
    let lang = |f: &Form, id: &str| f.item(id).expect(id).lang;
    let shown = |f: &Form, id: &str| match &f.item(id).expect(id).control {
        Control::Label { text, .. } => text.clone(),
        Control::Lines(lines) => lines.concat(),
        other => panic!("{id} is {other:?}"),
    };
    let mut s = sheet(Stage::Asking { ready: true });
    s.facts[0].1 = long.clone();
    s.note = format!("漢字 {}の", "word ".repeat(200));
    let f = form(&s, &text, 11, TextUnits::ONE);
    for id in [FACT_IDS[0].1, NOTE] {
        assert!(!shown(&f, id).contains('の'), "{id}'s kana is cut off");
        assert_eq!(lang(&f, id), Some(Ja), "{id}");
    }
    let mut s = sheet(running(true));
    if let Stage::Running { doing, .. } = &mut s.stage {
        *doing = long;
    }
    let f = form(&s, &text, 11, TextUnits::ONE);
    assert!(!shown(&f, DOING).contains('の'));
    assert_eq!(lang(&f, DOING), Some(Ja));
}
