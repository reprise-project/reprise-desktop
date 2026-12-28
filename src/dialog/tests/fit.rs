use super::*;
use reprisekit::controls::traycustomize::{Behaviour, Entry, Wording};
use reprisekit::controls::{endsession, locationprompt};
use reprisekit::interface::Interface;

fn measured_forms() -> Vec<Measured> {
    vec![
        Measured::EndSession(endsession::Fields {
            goal: Goal::Restart,
            rows: vec![endsession::Row {
                name: "Text Editor".into(),
                reason: "Unsaved changes".into(),
            }],
            icon: None,
            critical: false,
            unchecked: false,
            closed: endsession::Closed::None,
            room: None,
        }),
        Measured::Location(crate::location::tests::maps()),
        Measured::Consent(reprisekit::controls::msgbox::Fields {
            text: crate::dialogview::tests::calc_launcher().text,
            icon: Some(crate::raster::Canvas::new(32, 32)),
            buttons: (reprisefs::program::launcher_buttons(true).iter())
                .map(|b| b.label())
                .collect(),
            default: 2,
            ..Default::default()
        }),
    ]
}

fn opened_measured(m: &Measured, theme: &Theme, text: &TextRenderer) -> Dialog {
    let form = FormDialog::unbuilt(m.clone(), FormKind::EndSession);
    let mut d = Dialog::new("Measured", Style::Form(Box::new(form)), Placement::Center);
    d.fit(theme, text, 1);
    d
}

#[test]
fn a_measured_dialog_is_built_again_at_a_new_text_size_and_font() {
    let tahoma = tahoma();
    let dejavu = TextRenderer::load(&FontConfig {
        family: vec!["DejaVu Sans".into()],
        ..FontConfig::default()
    });
    let one = Theme::default();
    let big = Theme::default().with_text_size(200);
    let mut moves = vec![((&one, &tahoma), (&big, &tahoma)), ((&big, &tahoma), (&one, &tahoma))];
    if dejavu.has_face("DejaVu Sans") {
        moves.push(((&one, &dejavu), (&one, &tahoma)));
    }
    for (i, m) in measured_forms().iter().enumerate() {
        for &((from, from_text), (to, to_text)) in &moves {
            let mut d = opened_measured(m, from, from_text);
            d.fit(to, to_text, 1);
            let mut new = opened_measured(m, to, to_text);
            // The form built again keeps its wait, which holds the time it opened.
            let old = d.form().expect("a form").open_page();
            new.form_mut().expect("a form").open_page_mut().carry_gate(old);
            assert!(d == new, "form {i}");
        }
    }
    for open in [|| Dialog::run(&history()), || yes_no("a.txt")] {
        let (mut d, mut new) = (open(), open());
        d.fit(&one, &tahoma, 1);
        d.fit(&big, &tahoma, 1);
        new.fit(&big, &tahoma, 1);
        let [grown, fresh] = [&d, &new].map(|d| DialogLayout::compute(&big, d));
        assert_eq!(grown, fresh, "{}", d.title);
    }
}

#[test]
fn a_measured_dialog_built_again_keeps_what_its_controls_hold() {
    use reprisekit::controls::form::Control;
    let text = TextRenderer::load(&FontConfig::default());
    let big = Theme::default().with_text_size(200);
    for m in measured_forms() {
        let mut d = opened_measured(&m, &Theme::default(), &text);
        let form = d.form_mut().expect("a form").open_page_mut();
        let rows = vec![endsession::Row { name: "Mail".into(), reason: String::new() }];
        match m {
            Measured::Location(_) => form.set_check(locationprompt::REMEMBER, false),
            Measured::EndSession(_) => {
                assert_ne!(endsession::set_rows(form, &rows), endsession::Refill::Same)
            }
            Measured::Consent(_) => assert!(form.is_consent()),
            Measured::Template(_) | Measured::EndProgram { .. } => {}
        }
        let last = form.items.iter().rev().find_map(|it| match it.control {
            Control::Button { .. } => Some(it.id),
            _ => None,
        });
        form.focus_id(last.expect("a button"));
        let before = form.clone();
        d.fit(&big, &text, 1);
        let after = d.form().map(|f| f.open_page()).unwrap();
        let focused = |f: &reprisekit::controls::form::Form| f.focus().map(|i| f.items[i].id);
        assert_eq!(focused(after), focused(&before));
        for a in &after.items {
            if !matches!(a.control, Control::Label { .. } | Control::Lines(_)) {
                assert_eq!(Some(&a.control), before.control(a.id));
            }
        }
    }
}

/// The usable area of a 1920x1080 output over a 40 px taskbar.
const AREA_1080P: (i32, i32) = (1920, 1040);

pub(super) fn tray_dialog(theme: &Theme) -> Dialog {
    let entry = |key: &str, name: &str| Entry {
        key: key.into(),
        name: name.into(),
        detail: format!("{name}: all is well"),
        icon: std::sync::Arc::from([]),
        passive: false,
        behaviour: Behaviour::Auto,
    };
    let w = Wording::of(theme);
    Dialog::tray_customize(TrayCustomize::new(
        w,
        vec![entry("nm-applet", "Network"), entry("volume", "Volume")],
        vec![entry("sticky", "Sticky Keys")],
        (w == Wording::Glass).then_some(false),
        theme.look.controls_at_100(),
    ))
}

fn system_dialog(theme: &Theme) -> Dialog {
    use reprisekit::trayart::SystemIcon;
    let entries = (SystemIcon::ALL.into_iter())
        .map(|icon| Entry {
            key: icon.name().into(),
            name: icon.label(),
            detail: String::new(),
            icon: std::sync::Arc::from([]),
            passive: false,
            behaviour: Behaviour::Show,
        })
        .collect();
    let w = Wording::of(theme);
    Dialog::tray_customize(TrayCustomize::system(w, entries, theme.look.controls_at_100()))
}

#[test]
fn the_tray_customize_page_grows_and_fits_its_output() {
    let text = TextRenderer::load(&FontConfig::default());
    let glass = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass);
    let mut d = tray_dialog(&glass);
    let client = |d: &Dialog| d.tray().unwrap().client();
    d.fit_in(&glass, &text, AREA_1080P, 1);
    assert_eq!(client(&d), (1184, 602));
    let big = glass.with_text_size(150);
    d.fit_in(&big, &text, AREA_1080P, 1);
    assert_eq!(client(&d), big.text.size((1184, 602)));
    let huge = glass.with_text_size(200);
    d.fit_in(&huge, &text, AREA_1080P, 1);
    let l = DialogLayout::compute(&huge, &d);
    assert!(l.size.0 <= AREA_1080P.0 && l.size.1 <= AREA_1080P.1, "{:?}", l.size);
    let client = l.page.unwrap();
    let tray = d.tray().unwrap().layout(&text, huge.fonts.size_px, (client.x, client.y));
    assert!(tray.page_bar.is_some(), "the page scrolls");
    assert_eq!(tray.band.unwrap().bottom(), client.bottom());
    d.fit_in(&glass, &text, AREA_1080P, 1);
    assert_eq!(d.tray().unwrap().client(), (1184, 602), "back at 100%");
}

#[test]
fn the_tray_customize_dialog_fits_a_small_output_at_200() {
    // At 100% only Glass narrows: its 1184 px page is wider than the output.
    const AREA_768: (i32, i32) = (1024, 708);
    const AREA_600: (i32, i32) = (800, 560);
    let text = TextRenderer::load(&FontConfig::default());
    for (i, area) in [
        (Interface::Classic, AREA_768),
        (Interface::Blue, AREA_768),
        (Interface::Glass, AREA_768),
        (Interface::Glass, AREA_600),
    ] {
        let theme = reprisekit::interfaces::theme_for(i);
        let mut d = tray_dialog(&theme);
        d.fit(&theme, &text, 1);
        let whole = DialogLayout::compute(&theme, &d);
        d.fit_in(&theme, &text, area, 1);
        let fitted = DialogLayout::compute(&theme, &d);
        if i != Interface::Glass {
            assert_eq!(fitted, whole, "{i:?} at 100%");
        }
        let huge = theme.with_text_size(200);
        d.fit_in(&huge, &text, area, 1);
        let l = DialogLayout::compute(&huge, &d);
        assert!(l.size.0 <= area.0 && l.size.1 <= area.1, "{i:?} in {area:?}: {:?}", l.size);
        let tray = d.tray().unwrap();
        let client = tray.client();
        let parts = tray.layout(&text, huge.fonts.size_px, (0, 0));
        assert!(parts.cancel.right() <= client.0, "{i:?} in {area:?}");
        assert!(parts.cancel.bottom() <= client.1, "{i:?} in {area:?}");
        let cut = tray.overflows(&text, huge.fonts.size_px);
        assert_eq!(cut, vec![], "{i:?} in {area:?}");
    }
}

#[test]
fn a_message_box_at_200_narrows_to_a_portrait_output() {
    const PORTRAIT: (i32, i32) = (768, 1300);
    let text = TextRenderer::load(&FontConfig::default());
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i).with_text_size(200);
        let mut d = yes_no("notes.txt");
        d.fit(&theme, &text, 1);
        let whole = DialogLayout::compute(&theme, &d);
        d.fit_in(&theme, &text, AREA_1080P, 1);
        assert_eq!(DialogLayout::compute(&theme, &d), whole, "{i:?}");
        d.fit_in(&theme, &text, PORTRAIT, 1);
        let w = DialogLayout::compute(&theme, &d).size.0;
        assert!(whole.size.0 > PORTRAIT.0 && w <= PORTRAIT.0, "{i:?}: {w}");
        let Style::Form(f) = &d.style else {
            panic!("a form");
        };
        for id in &reprisekit::controls::dlgtemplate::BUTTON_IDS[..2] {
            let b = f.form.rect(id).unwrap();
            assert!(b.x >= 0 && b.right() <= w, "{i:?}: {id} at {b:?}");
        }
    }
}

#[test]
fn the_session_end_box_gives_up_list_rows_to_fit_a_short_work_area() {
    const SHORT: (i32, i32) = (720, 396);
    let text = tahoma();
    let list_h =
        |d: &mut Dialog| d.end_session_form().unwrap().item(endsession::LIST).unwrap().rect.height;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i).with_text_size(150);
        let mut d = opened_measured(&measured_forms()[0], &theme, &text);
        d.fit_in(&theme, &text, AREA_1080P, 1);
        assert_eq!(list_h(&mut d), 106, "{i:?}: six rows on a tall screen");
        d.fit_in(&theme, &text, SHORT, 1);
        let size = DialogLayout::compute(&theme, &d).size;
        assert!(size.1 <= SHORT.1, "{i:?}: {size:?}");
        let h = list_h(&mut d);
        assert!((2 * 17 + 4..106).contains(&h), "{i:?}: a shorter list, {h}");
        d.fit_in(&theme, &text, (720, 120), 1);
        assert_eq!(list_h(&mut d), 2 * 17 + 4, "{i:?}: never under two rows");
    }
}

fn form_dialogs(theme: &Theme, text: &TextRenderer) -> Vec<Dialog> {
    measured_forms().iter().map(|m| opened_measured(m, theme, text)).collect()
}

fn with_restart_into() -> Dialog {
    let mut d = turn_off();
    assert!(d.offer_restart_into(true));
    assert!(d.offer_updates(true, false));
    d
}

fn template_dialogs() -> Vec<Dialog> {
    let paths: Vec<std::path::PathBuf> = vec!["/d/a".into(), "/d/b".into()];
    let mut ds = vec![
        Dialog::run(&history()),
        log_off(),
        turn_off(),
        with_restart_into(),
        Dialog::greeter_turn_off(),
        Dialog::confirm_delete_icons(vec!["computer".into()], paths.clone()),
        Dialog::end_program("Text Editor", crate::hang::Proc::bare(42)),
        Dialog::error("Run", "Reprise cannot find 'frobnicate'.".into()),
    ];
    ds.extend(
        [
            crate::desktop::Place::Documents,
            crate::desktop::Place::Computer,
            crate::desktop::Place::Home,
        ]
        .map(|p| Dialog::confirm_hide(p, &p.label())),
    );
    ds.extend(
        [
            crate::keyfilter::Aid::StickyKeys,
            crate::keyfilter::Aid::SlowKeys,
            crate::keyfilter::Aid::MouseKeys,
        ]
        .map(|aid| Dialog::key_aid_prompt(aid, true)),
    );
    for settings in [true, false] {
        ds.extend([true, false].map(|on| Dialog::high_contrast_prompt(on, settings)));
    }
    ds.push(Dialog::ease_of_access(&reprisekit::controls::easeofaccess::Fields {
        high_contrast: true,
        reader: None,
    }));
    ds
}

#[test]
fn every_dialog_fits_its_text_under_every_interface() {
    let mut over = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for family in reprisekit::interfaces::faces(i) {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.clone()],
                ..reprisekit::interfaces::theme_for(i).fonts
            });
            if !text.has_face(&family) {
                continue;
            }
            for pct in [100, 125, 150, 175, 200] {
                let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
                let px = theme.fonts.size_px;
                let mut put = |title: &str, what: String| {
                    over.push(format!("{family}, {}, {pct}%, {title}: {what}", i.name()))
                };
                for d in form_dialogs(&theme, &text) {
                    for (id, by) in d.form().unwrap().open_page().overflows(&text, px) {
                        put(&d.title, format!("{id} {by} px over"));
                    }
                }
                for mut d in template_dialogs() {
                    d.fit(&theme, &text, 1);
                    if let Some(f) = d.form() {
                        for (id, by) in f.open_page().overflows(&text, px) {
                            put(&d.title, format!("{id} {by} px over"));
                        }
                    }
                }
                for mut d in [tray_dialog(&theme), system_dialog(&theme)] {
                    d.fit_in(&theme, &text, AREA_1080P, 1);
                    let l = DialogLayout::compute(&theme, &d);
                    if l.size.0 > AREA_1080P.0 || l.size.1 > AREA_1080P.1 {
                        put(&d.title, format!("{:?} past a 1080p output", l.size));
                    }
                    for (part, by) in d.tray().unwrap().overflows(&text, px) {
                        put(&d.title, format!("{part} {by} px over"));
                    }
                }
            }
        }
    }
    assert!(over.is_empty(), "{}", over.join("\n"));
}

#[test]
fn every_dialog_draws_its_text_uncut_at_scale_1_and_2() {
    let mut cut = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for family in reprisekit::interfaces::faces(i) {
            let text = TextRenderer::load(&FontConfig {
                family: vec![family.clone()],
                ..reprisekit::interfaces::theme_for(i).fonts
            });
            if !text.has_face(&family) {
                continue;
            }
            for pct in [100, 150] {
                let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
                let mut ds = form_dialogs(&theme, &text);
                ds.extend(template_dialogs().into_iter().map(|mut d| {
                    d.fit(&theme, &text, 1);
                    d
                }));
                for d in ds {
                    for s in [1, 2] {
                        let mut d = d.clone();
                        d.fit(&theme, &text, s);
                        let l = DialogLayout::compute_at(&theme, &d, s);
                        let (_, cuts) = reprisekit::pins::clipped_ink(|| {
                            render(&theme.scaled(s), text.for_output(s), &l, &d)
                        });
                        for c in cuts {
                            cut.push(format!(
                                "{family}, {}, {pct}% @{s}, {}: {:?} {} rows, {} cols cut",
                                i.name(),
                                d.title,
                                c.text,
                                c.rows,
                                c.cols
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(cut.is_empty(), "{}", cut.join("\n"));
}

#[test]
fn a_launcher_box_draws_the_rows_it_was_laid_out_in_at_scale_2() {
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let text = TextRenderer::load(&reprisekit::interfaces::theme_for(i).fonts);
        for pct in [100, 150, 200] {
            let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            for n in 1..12 {
                let exec = format!("true {}", "--with=something ".repeat(n));
                let ask = crate::dialogview::tests::launcher_ask(&format!(
                    "[Desktop Entry]\nType=Application\nName=Long\nExec={exec}\n"
                ));
                let mut d = Dialog::ask_launcher("long.desktop".into(), &ask);
                d.fit(&theme, &text, 2);
                let form = d.form().unwrap().open_page();
                let width = form.rect("text").unwrap().width * 2;
                let px = theme.fonts.size_px * 2;
                assert_eq!(
                    form.note_rows("text", text.for_output(2), width, px),
                    form.lines("text").map(<[String]>::len),
                    "{i:?} at {pct} %, {n} arguments"
                );
            }
        }
    }
}

#[test]
fn prompts_and_form_dialogs_grow_with_the_text_size() {
    let text = tahoma();
    let theme = Theme::default().with_text_size(150);
    let u = theme.text;
    let mut d = yes_no("a.txt");
    let base = laid(&Theme::default(), &text, &mut d);
    let l = laid(&theme, &text, &mut d);
    assert_eq!(l.size.0, 6 + u.len(base.size.0 - 6));
    for b in &l.buttons {
        assert!((u.len(23) - 1..=u.len(23) + 1).contains(&b.height));
        assert!(b.right() <= l.size.0 - 3 && b.bottom() <= l.size.1 - 3);
    }
    let icon = l.icon.unwrap();
    assert_eq!((icon.width, icon.height), (ICON_PX, ICON_PX));

    let at = |theme: &Theme| {
        let mut d = Dialog::location_prompt(&crate::location::tests::maps());
        d.fit(theme, &text, 1);
        let l = DialogLayout::compute(theme, &d);
        let deny = d.form().unwrap().open_page().rect(locationprompt::DENY);
        (d, l, deny.unwrap())
    };
    let (_, one, one_deny) = at(&Theme::default());
    let (prompt, l, deny) = at(&theme);
    assert_eq!(l.size.0, 6 + u.len(one.size.0 - 6));
    assert!(deny.width > one_deny.width);
    assert!(deny.right() <= l.size.0 && deny.bottom() <= l.size.1);
    let c = render(&theme, &text, &l, &prompt);
    assert_eq!((c.width as i32, c.height as i32), l.size);
}

/// Every kind of template box, with a `|` in its text where the text names a file or program.
fn bar_dialogs() -> Vec<Dialog> {
    use reprisefs::program::{Asked, Program, Question, ScriptOpen};
    let q = Question::new(std::path::Path::new("/d/a|b.sh"), Asked::Script);
    vec![
        Dialog::run_not_found("a|b"),
        Dialog::run_other_computer("file://nas/a|b", "smb://nas/a|b"),
        Dialog::run_no_opener("steam://a|b"),
        Dialog::ask_run("/d/a|b.sh".into(), ScriptOpen::Terminal, Program::Script, &q),
        Dialog::ask_open("/d/a|b.txt".into(), None, false, &q),
        Dialog::ask_mount("/d/a|b.iso".into()),
        Dialog::ask_remove_from_start("/d/a|b.AppImage".into()),
        Dialog::file_gone("/d/a|b.AppImage".as_ref()),
        Dialog::ask_remove_pin(
            "a|b",
            &reprisefs::apps::Gone::Folder("/d/a|b".into()),
            crate::dialog::Pin::Entry("/d/a|b.desktop".into()),
        ),
        Dialog::ask_remove_pin(
            "a|b",
            &reprisefs::apps::Gone::File("/d/a|b.AppImage".into()),
            crate::dialog::Pin::Icon("/d/a|b.desktop".into()),
        ),
        Dialog::ask_remove_uninstalled("a|b", crate::dialog::Pin::Button("a|b.desktop".into())),
        Dialog::ask_remove_uninstalled(
            "a|b",
            crate::dialog::Pin::Leftovers(vec![
                reprisefs::wine::Leftover {
                    name: "a|b".into(),
                    file: "/d/a|b.desktop".into(),
                };
                12
            ]),
        ),
        Dialog::confirm_hide(crate::desktop::Place::Computer, "a|b"),
        Dialog::confirm_delete_icons(vec!["computer".into()], vec!["/d/a|b".into()]),
        Dialog::key_aid_prompt(crate::keyfilter::Aid::StickyKeys, false),
        Dialog::end_program("a|b", crate::hang::Proc::bare(42)),
        Dialog::run(&history()),
        Dialog::rename_desktop(0, Some(&"a|b".into())),
    ]
}

fn drawn_at(theme: &Theme, text: &TextRenderer, mut d: Dialog, s: i32) -> Canvas {
    d.fit(theme, text, s);
    let l = DialogLayout::compute_at(theme, &d, s);
    render(&theme.scaled(s), text.for_output(s), &l, &d)
}

#[test]
fn a_bar_hanging_past_the_descent_keeps_its_ink() {
    // Tahoma's `|` hangs a row past the font's descent at 14 and 22 px.
    let mut cut = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let text = match i {
            Interface::Glass => TextRenderer::load(&reprisekit::interfaces::theme_for(i).fonts),
            _ => tahoma(),
        };
        for pct in [100, 125, 150, 175, 200] {
            let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            for d in bar_dialogs() {
                let title = d.title.clone();
                for s in [1, 2] {
                    let (_, cuts) =
                        reprisekit::pins::clipped_ink(|| drawn_at(&theme, &text, d.clone(), s));
                    cut.extend(
                        cuts.into_iter()
                            .map(|c| (format!("{} {pct}% @{s} {title}", i.name()), c.text, c.rows)),
                    );
                }
            }
        }
    }
    assert_eq!(cut, Vec::new(), "(look, text size, scale, box, line, ink rows cut)");
}

#[test]
fn a_box_taller_than_its_output_scrolls_whole_inside_its_frame() {
    let text = tahoma();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i).with_text_size(200);
        for area in [(1024, 540), (700, 420)] {
            let case = format!("{i:?} in {area:?}");
            let mut d = crate::dialogview::tests::long_launcher();
            d.fit_in(&theme, &text, area, 1);
            let l = DialogLayout::compute(&theme, &d);
            assert!(l.size.0 <= area.0 && l.size.1 == area.1, "{case}: {:?}", l.size);
            let client = l.frame.unwrap().client;
            let icon = Canvas::new(32, 32).filled(Color::rgb(200, 10, 20));
            // What is drawn outside the client, and whether Allow Launching shows whole.
            let drawn = |d: &Dialog| {
                let cues = Cues::default();
                let c = draw_at(&theme, &text, &l, Some(&icon), None, d, cues, true, None, None);
                let mut frame = c.clone();
                frame.fill_rect(client, Color::rgb(0, 0, 0));
                (frame, c)
            };
            let shows = |d: &Dialog| {
                let f = &d.form().unwrap().form;
                let (r, clip) = (f.rect("btn0").unwrap(), f.fit.as_ref().unwrap().clip(f));
                assert_eq!(f.fit.as_ref().unwrap().hbar(f), None, "{case}: its text wraps");
                clip.intersect(&r) == r
            };
            let (frame, top) = drawn(&d);
            assert!(!shows(&d), "{case}: it opens at its top");
            // The first turn leaves the icon half over the client's edge.
            for rows in [2, 100] {
                assert_eq!(d.wheel(None, rows), Outcome::Redraw, "{case}");
                let (around, whole) = drawn(&d);
                assert!(around.pixels == frame.pixels, "{case}: {rows} rows draw in the client");
                assert!(whole.pixels != top.pixels, "{case}");
            }
            assert!(shows(&d), "{case}: at its end");
            d.fit_in(&theme, &text, AREA_1080P, 1);
            assert!(d.form().unwrap().form.fit.is_none(), "{case}: a screen that holds it");
        }
    }
}
