use super::*;

/// A dialog open when the text size changes lays out as one opened at the new size: the
/// config reload refits every open dialog (`configwatch::retheme`).
#[test]
fn an_open_dialog_lays_out_again_at_a_new_text_size() {
    use reprisekit::controls::locationprompt;
    let text = tahoma();
    let one = Theme::default();
    let big = Theme::default().with_text_size(200);
    let opened = |theme: &Theme| {
        let (px, u) = (theme.fonts.size_px, theme.text);
        let mut ds = vec![
            Dialog::run(&history()),
            yes_no("a.txt"),
            Dialog::location_prompt(
                &locationprompt::Fields {
                    program: "Maps".into(),
                    icon: None,
                },
                "maps.desktop".into(),
                &text,
                px,
                u,
            ),
        ];
        ds.iter_mut().for_each(|d| d.fit(theme, &text, 1));
        ds
    };
    for (mut d, fresh) in opened(&one).into_iter().zip(opened(&big)) {
        d.fit(&big, &text, 1);
        assert_eq!(
            DialogLayout::compute(&big, &d),
            DialogLayout::compute(&big, &fresh),
            "{}",
            d.title
        );
    }
}

fn measured_forms() -> Vec<Measured> {
    use reprisekit::controls::{endsession, locationprompt};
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
        Measured::Location(locationprompt::Fields {
            program: "Maps".into(),
            icon: None,
        }),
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
    let (px, u) = (theme.fonts.size_px, theme.text);
    let form = FormDialog::measured(m.clone(), FormKind::EndSession, text, px, u);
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
    let mut moves = vec![
        ((&one, &tahoma), (&big, &tahoma)),
        ((&big, &tahoma), (&one, &tahoma)),
    ];
    if dejavu.has_face("DejaVu Sans") {
        moves.push(((&one, &dejavu), (&one, &tahoma)));
    }
    for (i, m) in measured_forms().iter().enumerate() {
        for &((from, from_text), (to, to_text)) in &moves {
            let mut d = opened_measured(m, from, from_text);
            d.fit(to, to_text, 1);
            assert!(d == opened_measured(m, to, to_text), "form {i}");
        }
    }
}

#[test]
fn a_measured_dialog_built_again_keeps_what_its_controls_hold() {
    use reprisekit::controls::form::Control;
    use reprisekit::controls::{endsession, locationprompt};
    let text = TextRenderer::load(&FontConfig::default());
    let big = Theme::default().with_text_size(200);
    for m in measured_forms() {
        let mut d = opened_measured(&m, &Theme::default(), &text);
        let form = d.form_mut().expect("a form").open_page_mut();
        let rows = vec![endsession::Row {
            name: "Mail".into(),
            reason: String::new(),
        }];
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
                assert_eq!(Some(&a.control), before.item(a.id).map(|b| &b.control));
            }
        }
    }
}

/// The usable area of a 1920x1080 output over a 40 px taskbar.
const AREA_1080P: (i32, i32) = (1920, 1040);

/// The tray's Customize dialog in `theme`'s words over three items, as the tray opens it.
pub(super) fn tray_dialog(theme: &Theme) -> Dialog {
    use reprisekit::controls::traycustomize::{Behaviour, Entry, Wording};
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

/// The tray's System Icons list in `theme`'s words, as Customize opens it.
fn system_dialog(theme: &Theme) -> Dialog {
    use reprisekit::controls::traycustomize::{Behaviour, Entry, Wording};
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
    Dialog::tray_customize(TrayCustomize::system(
        w,
        entries,
        theme.look.controls_at_100(),
    ))
}

/// At 100% the tray's Customize page keeps its 1184x602 client on a 1080p output; at 150% it
/// grows with the text, and at 200% it fits the output, its page scrolling above the band.
/// A text size change while it is open lays it out again.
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
    assert!(
        l.size.0 <= AREA_1080P.0 && l.size.1 <= AREA_1080P.1,
        "{:?}",
        l.size
    );
    let client = l.page.unwrap();
    let tray = d
        .tray()
        .unwrap()
        .layout(&text, huge.fonts.size_px, (client.x, client.y));
    assert!(tray.page_bar.is_some(), "the page scrolls");
    assert_eq!(tray.band.unwrap().bottom(), client.bottom());
    d.fit_in(&glass, &text, AREA_1080P, 1);
    assert_eq!(d.tray().unwrap().client(), (1184, 602), "back at 100%");
}

/// At 200% on an 800x600 output Glass's Customize page stacks its rows and keeps inside the
/// work area, its buttons in the client.
#[test]
fn the_glass_tray_customize_page_fits_an_800x600_output_at_200() {
    const AREA_600: (i32, i32) = (800, 560);
    let text = TextRenderer::load(&FontConfig::default());
    let theme = reprisekit::interfaces::theme_for(reprisekit::interface::Interface::Glass)
        .with_text_size(200);
    let mut d = tray_dialog(&theme);
    d.fit_in(&theme, &text, AREA_600, 1);
    let l = DialogLayout::compute(&theme, &d);
    assert!(
        l.size.0 <= AREA_600.0 && l.size.1 <= AREA_600.1,
        "{:?}",
        l.size
    );
    let tray = d.tray().unwrap();
    let client = tray.client();
    let parts = tray.layout(&text, theme.fonts.size_px, (0, 0));
    assert!(parts.cancel.right() <= client.0);
    assert!(parts.cancel.bottom() <= client.1);
    assert_eq!(tray.overflows(&text, theme.fonts.size_px), vec![]);
}

/// At 200% on a 1024x768 output the Customize dialog keeps inside the work area with its
/// buttons in the client, under each interface; at 100% Classic's and Blue's room changes
/// nothing (Glass's 1184 px page narrows to the output at any size).
#[test]
fn the_tray_customize_dialog_fits_a_small_output_at_200() {
    use reprisekit::interface::Interface;
    const AREA_768: (i32, i32) = (1024, 708);
    let text = TextRenderer::load(&FontConfig::default());
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i);
        let mut d = tray_dialog(&theme);
        d.fit(&theme, &text, 1);
        let whole = DialogLayout::compute(&theme, &d);
        d.fit_in(&theme, &text, AREA_768, 1);
        let fitted = DialogLayout::compute(&theme, &d);
        if i != Interface::Glass {
            assert_eq!(fitted, whole, "{i:?} at 100%");
        }
        let huge = theme.with_text_size(200);
        d.fit_in(&huge, &text, AREA_768, 1);
        let l = DialogLayout::compute(&huge, &d);
        assert!(
            l.size.0 <= AREA_768.0 && l.size.1 <= AREA_768.1,
            "{i:?}: {:?}",
            l.size
        );
        let tray = d.tray().unwrap();
        let client = tray.client();
        let parts = tray.layout(&text, huge.fonts.size_px, (0, 0));
        assert!(parts.cancel.right() <= client.0, "{i:?}");
        assert!(parts.cancel.bottom() <= client.1, "{i:?}");
    }
}

/// Under every interface a message box at 200% is as wide as a portrait output at most, with both
/// buttons on it, and a wide output changes nothing.
#[test]
fn a_message_box_at_200_narrows_to_a_portrait_output() {
    use reprisekit::interface::Interface;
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
    use reprisekit::controls::endsession;
    use reprisekit::interface::Interface;
    const SHORT: (i32, i32) = (720, 396);
    let text = tahoma();
    let list_h = |d: &mut Dialog| {
        d.end_session_form()
            .unwrap()
            .item(endsession::LIST)
            .unwrap()
            .rect
            .height
    };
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

/// Every compositor dialog laid out as a form, under each interface, at each text size.
fn form_dialogs(theme: &Theme, text: &TextRenderer) -> Vec<Dialog> {
    measured_forms()
        .iter()
        .map(|m| opened_measured(m, theme, text))
        .collect()
}

/// Every compositor dialog drawn from a template or as a Welcome panel.
fn template_dialogs() -> Vec<Dialog> {
    let paths: Vec<std::path::PathBuf> = vec!["/d/a".into(), "/d/b".into()];
    let mut ds = vec![
        Dialog::run(&history()),
        log_off(),
        turn_off(),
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
    ds
}

/// Forms and templates through `Form::overflows`, the tray's sheets through theirs.
#[test]
fn every_dialog_fits_its_text_under_every_interface() {
    use reprisekit::interface::Interface;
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
                    over.push(format!("{family}, {}, {pct}%, {title}: {what}", i.as_str()))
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

/// Every template and form dialog drawn as on a scale 1 and a scale 2 output, under each interface
/// and face at 100% and 150%: no glyph is cut by the rect its line was laid in.
#[test]
fn every_dialog_draws_its_text_uncut_at_scale_1_and_2() {
    use reprisekit::interface::Interface;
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
                                i.as_str(),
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

/// At 150% and 200% Run grows inside its frame: its lines sit a grown line apart and fit
/// their rows, the field holds a grown line, its open list's rows grow, and the buttons sit
/// inside the dialog under the field. 100% is Run as laid out.
#[test]
fn run_grows_with_the_text_size() {
    let text = tahoma();
    let one = laid(&Theme::default(), &text, &mut Dialog::run(&history()));
    assert_eq!(one.size, (347, 179));
    for pct in [150, 200] {
        let theme = Theme::default().with_text_size(pct);
        let (u, px) = (theme.text, theme.fonts.size_px);
        let mut d = Dialog::run(&history());
        let l = laid(&theme, &text, &mut d);
        let caption_grow = theme.metrics.caption_height - 18;
        assert_eq!(l.size.0, 2 * 3 + u.len(347 - 6), "{pct}%");
        assert_eq!(l.size.1, 21 + caption_grow + u.len(179 - 24) + 3, "{pct}%");
        for pair in l.lines.windows(2) {
            assert!(pair[0].0.bottom() <= pair[1].0.y, "{pct}%: lines apart");
        }
        for (r, line) in &l.lines {
            assert!(text.measure(line, false, px) <= r.width, "{pct}%: {line:?}");
            assert!(r.height >= u.len(LINE_H) - 1, "{pct}%");
        }
        let field = l.field.unwrap();
        assert!(
            field.height >= px as i32 + 6,
            "{pct}%: the field holds a line"
        );
        assert!(l.lines.last().unwrap().0.bottom() <= field.y);
        d.key(Key::Drop);
        let (_, list) = draw_drop(&theme, &text, &d).unwrap();
        let rows = history().len() as i32;
        assert_eq!(list.height, rows * u.len(13) + 2, "{pct}%");
        for b in &l.buttons {
            assert!(b.y >= field.bottom(), "{pct}%");
            assert!(
                b.right() <= l.size.0 - 3 && b.bottom() <= l.size.1 - 3,
                "{pct}%"
            );
        }
        let c = render(&theme, &text, &l, &d);
        assert_eq!((c.width as i32, c.height as i32), l.size);
    }
}

/// A message box and a form dialog at 150%: the template's client grows by the units, and a
/// form dialog's outer size and its page's controls grow from the client's corner.
#[test]
fn prompts_and_form_dialogs_grow_with_the_text_size() {
    use reprisekit::controls::locationprompt;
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

    let fields = locationprompt::Fields {
        program: "Maps".into(),
        icon: None,
    };
    let at = |theme: &Theme| {
        let (px, u) = (theme.fonts.size_px, theme.text);
        let mut d = Dialog::location_prompt(&fields, "maps.desktop".into(), &text, px, u);
        d.fit(theme, &text, 1);
        let l = DialogLayout::compute(theme, &d);
        let deny = d.form().unwrap().open_page().rect(locationprompt::DENY);
        (d, l, deny.unwrap())
    };
    let (_, one, one_deny) = at(&Theme::default());
    let (prompt, l, deny) = at(&theme);
    assert_eq!(l.size.0, 6 + u.len(one.size.0 - 6));
    assert!(deny.width > one_deny.width, "the buttons grow");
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
        Dialog::ask_run(
            "/d/a|b.sh".into(),
            ScriptOpen::Terminal,
            Program::Script,
            &q,
        ),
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

/// Draws `d` fitted to `theme` as on a scale `s` output.
fn drawn_at(theme: &Theme, text: &TextRenderer, mut d: Dialog, s: i32) -> Canvas {
    d.fit(theme, text, s);
    let l = DialogLayout::compute_at(theme, &d, s);
    render(&theme.scaled(s), text.for_output(s), &l, &d)
}

/// A box's text and Run's field label keep a `|` whole: Tahoma's hangs a row past the font's
/// descent at 14 and 22 px. At every text size, at scale 1 and 2, under each interface.
#[test]
fn a_bar_hanging_past_the_descent_keeps_its_ink() {
    use reprisekit::interface::Interface;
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
                    cut.extend(cuts.into_iter().map(|c| {
                        (
                            format!("{} {pct}% @{s} {title}", i.as_str()),
                            c.text,
                            c.rows,
                        )
                    }));
                }
            }
        }
    }
    assert_eq!(
        cut,
        Vec::new(),
        "(look, text size, scale, box, line, ink rows cut)"
    );
}

/// Run's not-found box and the mount question with a `|` in the name, at the text sizes and
/// scale where the bar hangs past the descent, under each interface.
#[test]
fn boxes_with_a_bar_are_pinned_at_grown_text_and_scale_2() {
    use reprisekit::interface::Interface;
    let text = tahoma();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [125, 175, 200] {
            let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            for (name, d) in [
                ("not found", Dialog::run_not_found("a|b")),
                ("mount", Dialog::ask_mount("/d/a|b.iso".into())),
            ] {
                for s in [1, 2] {
                    let c = drawn_at(&theme, &text, d.clone(), s);
                    let hash = reprisekit::pins::fnv(&c);
                    got.push((format!("{} {name} {pct}% @{s}", i.as_str()), hash));
                }
            }
        }
    }
    let pins = reprisekit::crate_dir!().join("tests/pins/dialog_bar.txt");
    reprisekit::pins::check_file(&pins, &got);
}
