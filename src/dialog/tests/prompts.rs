use super::*;

#[test]
fn delete_badge_pins_at_scale_1_and_2() {
    let mut got = Vec::new();
    for s in [1, 2] {
        let mut c = Canvas::new(32 * s as u32, 32 * s as u32);
        c.fill_rect(c.bounds(), Color::rgb(128, 128, 128));
        draw_delete_badge(&mut c, 0, 0, s);
        got.push((format!("@{s}"), reprisekit::pins::fnv(&c)));
    }
    let pins = reprisekit::crate_dir!().join("tests/pins/delete_badge.txt");
    reprisekit::pins::check_file(&pins, &got);
}

#[test]
fn a_message_box_focuses_its_default_button_and_reads_its_text() {
    use reprisekit::access::accesskit::Role;
    let (t, focus) = tree_of(&Dialog::key_aid_prompt(
        crate::keyfilter::Aid::StickyKeys,
        true,
    ));
    let yes = t.get(focus).unwrap();
    assert_eq!(yes.role(), Role::DefaultButton);
    assert_eq!(yes.label(), Some("Yes"));
    assert!(
        t.nodes()
            .any(|(_, n)| n.value().is_some_and(|v| v.contains("Turn on StickyKeys?"))),
        "the text is there"
    );
    let (t, focus) = tree_of(&turn_off());
    let list = t.get(focus).unwrap();
    assert_eq!(list.label(), Some("What do you want the computer to do?"));
    assert_eq!(list.value(), Some("Turn Off"));
}

#[test]
fn wrap_breaks_on_words_and_inside_words_too_long_for_a_line() {
    let text = TextRenderer::load(&FontConfig::default());
    let px = 11;
    let one = text.measure("aaaa", false, px);
    assert_eq!(
        wrap(&text, "aaaa bbbb cccc", one, px),
        vec!["aaaa", "bbbb", "cccc"]
    );
    let all = text.measure("aaaa bbbb cccc", false, px);
    assert_eq!(
        wrap(&text, "aaaa bbbb cccc", all, px),
        vec!["aaaa bbbb cccc"]
    );
    assert_eq!(
        wrap(
            &text,
            "toolongtofit",
            text.measure("toolong", false, px),
            px
        ),
        vec!["toolong", "tofit"]
    );
    assert!(wrap(&text, "   ", 100, px).is_empty());
}

#[test]
fn layout_stacks_text_field_and_buttons() {
    let theme = Theme::default();
    let text = tahoma();
    let mut d = Dialog::run(&[]);
    let l = laid(&theme, &text, &mut d);
    assert_eq!(l.size, (347, 179));
    assert_eq!(l.icon.unwrap(), Rect::new(14, 40, 32, 32));
    assert_eq!(l.lines.len(), 2, "the Run text wraps next to the icon");
    assert_eq!(l.lines[0].0, Rect::new(57, 40, 276, 13));
    assert_eq!(l.lines[1].0.y, 53);
    let field = l.field.unwrap();
    assert_eq!(field, Rect::new(57, 82, 275, 21));
    assert_eq!(l.field_label.unwrap().x, 14);
    assert_eq!(l.buttons.len(), 3);
    assert_eq!(l.buttons[0], Rect::new(96, 136, 75, 23));
    assert_eq!(l.buttons[1].x, 177);
    assert_eq!(l.buttons[2].right(), field.right() + 1);
    let b = l.buttons[1];
    let hit = l.hit(&d, b.x + 1, b.y + 1, &text, theme.fonts.size_px);
    assert!(
        matches!(hit, Some(DialogHit::Control(h)) if d.form().unwrap().form.items[h.item].id == "btn1"),
        "Cancel: {hit:?}"
    );
    assert_eq!(
        l.hit(&d, b.x - 1, b.y + 1, &text, theme.fonts.size_px),
        None
    );
    assert!(l.help.is_some() && l.drop.is_some());
    let mut c = yes_no("New Text Document");
    let l = laid(&theme, &text, &mut c);
    assert_eq!(l.size.0, 419);
    assert_eq!(l.icon.unwrap(), Rect::new(17, 38, 32, 32));
    assert_eq!(l.lines[0].0, Rect::new(65, 38, 330, 13));
    assert_eq!(l.lines.len(), 2);
    assert_eq!(l.buttons[0], Rect::new(239, 96, 80, 23));
    assert_eq!(l.buttons[1], Rect::new(326, 96, 80, 23));
    assert_eq!(l.size.1, 133);
}

#[test]
fn confirm_delete_icons_asks_about_the_places_then_the_files() {
    let theme = Theme::default();
    let text = tahoma();
    let hide = vec!["home".to_string()];
    let files = vec![
        std::path::PathBuf::from("/d/a.txt"),
        std::path::PathBuf::from("/d/b.txt"),
    ];
    let mut d = Dialog::confirm_delete_icons(hide.clone(), files.clone());
    assert_eq!(d.title, "Confirm Delete");
    let l = laid(&theme, &text, &mut d);
    let gaps: Vec<i32> = l.lines.windows(2).map(|w| w[1].0.y - w[0].0.y).collect();
    assert!(gaps.iter().all(|&g| g == LINE_H), "{gaps:?}");
    let blanks: Vec<usize> = (l.lines.iter().enumerate())
        .filter_map(|(i, (_, s))| s.is_empty().then_some(i))
        .collect();
    assert!(
        blanks.len() == 1 && blanks[0] > 0 && blanks[0] < l.lines.len() - 1,
        "one blank line under the question: {blanks:?}"
    );
    assert_eq!(l.buttons[0].y, l.lines.last().unwrap().0.bottom() + 17);
    let yes = Outcome::DeleteIcons {
        hide,
        files: files.clone(),
    };
    assert_eq!(d.key(Key::Enter), yes);
    assert_eq!(
        d.key(Key::Edit(EditKey::Insert("n".into()))),
        Outcome::DeleteIcons {
            hide: Vec::new(),
            files
        }
    );
    assert_eq!(d.key(Key::Escape), Outcome::Close);

    let mut places =
        Dialog::confirm_delete_icons(vec!["computer".into(), "home".into()], Vec::new());
    assert!(
        places
            .text
            .ends_with("\n\nTo restore them later, use the Background page of Reprise Settings.")
    );
    let l = laid(&theme, &text, &mut places);
    assert_eq!(l.size, (358, 152));
}

/// Confirm Delete on system icons, one for each sentence its second paragraph can have.
fn confirm_deletes() -> Vec<(&'static str, Dialog)> {
    use crate::desktop::Place;
    vec![
        (
            "computer",
            Dialog::confirm_hide(Place::Computer, "Computer"),
        ),
        (
            "documents",
            Dialog::confirm_hide(Place::Documents, "Documents"),
        ),
        (
            "icons",
            Dialog::confirm_delete_icons(vec!["computer".into()], Vec::new()),
        ),
        (
            "icons and files",
            Dialog::confirm_delete_icons(vec!["computer".into()], vec!["/d/a".into()]),
        ),
    ]
}

/// Confirm Delete's client wraps its text at the message box cap under every interface and text
/// size, every line fitting its column, the buttons inside it.
#[test]
fn confirm_delete_wraps_at_the_message_box_cap() {
    use reprisekit::interface::Interface;
    let text = tahoma();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for pct in [100, 150, 200] {
            let theme = reprisekit::interfaces::theme_for(i).with_text_size(pct);
            let (px, cap) = (
                theme.fonts.size_px,
                theme.text.len(reprisekit::controls::msgbox::WRAP_W),
            );
            for (name, mut d) in confirm_deletes() {
                let at = format!("{}, {pct}%, {name}", i.as_str());
                let l = laid(&theme, &text, &mut d);
                let client = l.frame.expect("a framed dialog").client;
                assert!(
                    client.width <= cap,
                    "{at}: {} px within {cap}",
                    client.width
                );
                for (r, line) in &l.lines {
                    assert!(
                        text.measure(line, false, px) <= r.width,
                        "{at}: {line:?} fits"
                    );
                }
                let (first, last) = (l.buttons[0], l.buttons[l.buttons.len() - 1]);
                assert!(
                    first.x > client.x && last.right() < client.right(),
                    "{at}: buttons"
                );
            }
        }
    }
}

#[test]
fn confirm_delete_is_pinned_in_every_interface_at_1_and_2() {
    use reprisekit::interface::Interface;
    let text = tahoma();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = reprisekit::interfaces::theme_for(i);
        for (name, d) in confirm_deletes() {
            for s in [1, 2] {
                let mut d = d.clone();
                d.fit(&theme, &text, s);
                let l = DialogLayout::compute_at(&theme, &d, s);
                let c = draw_at(
                    &theme.scaled(s),
                    text.for_output(s),
                    &l,
                    None,
                    None,
                    &d,
                    Lit::default(),
                    Cues::NONE,
                    true,
                    None,
                    None,
                );
                let hash = reprisekit::pins::fnv(&c);
                got.push((format!("{} {name} @{s}", i.as_str()), hash));
            }
        }
    }
    let pins = reprisekit::crate_dir!().join("tests/pins/confirm_delete.txt");
    reprisekit::pins::check_file(&pins, &got);
}

#[test]
fn confirm_hide_fits_its_text() {
    use crate::desktop::Place;
    let theme = Theme::default();
    let text = tahoma();
    let mut d = Dialog::confirm_hide(Place::Computer, "Computer");
    assert_eq!(d.title, "Confirm Delete");
    assert_eq!(d.icon.as_deref(), Some("folder-documents"));
    assert_eq!(d.art, Some(&[&reprisekit::art::icons::FOLDER_PAGE][..]));
    assert_eq!(
        d.text,
        "Are you sure you want to delete the Computer icon from your desktop?\n\n\
         To restore it later, use the Background page of Reprise Settings."
    );
    let l = laid(&theme, &text, &mut d);
    assert_eq!(l.icon.unwrap(), Rect::new(14, 33, 32, 32));
    assert_eq!((l.lines[0].0.x, l.lines[0].0.y), (65, 33));
    let yes = Outcome::HideSystemIcon("computer".into());
    assert_eq!(d.key(Key::Enter), yes);
    assert_eq!(d.key(Key::Edit(EditKey::Insert("y".into()))), yes);
    assert_eq!(
        d.key(Key::Edit(EditKey::Insert("n".into()))),
        Outcome::Close
    );
    assert_eq!(d.key(Key::Escape), Outcome::Close);
    let folder_restore = Some(
        "The contents of the folder will not be deleted. You can restore this icon \
         to the desktop on the Background page of Reprise Settings.",
    );
    let home = Dialog::confirm_hide(Place::Home, "u's Home");
    assert_eq!(home.text.split("\n\n").nth(1), folder_restore);
    let mut docs = Dialog::confirm_hide(Place::Documents, "Documents");
    assert_eq!(docs.text.split("\n\n").nth(1), folder_restore);
    let l = laid(&theme, &text, &mut docs);
    let c = draw_at(
        &theme,
        &text,
        &l,
        None,
        None,
        &docs,
        None,
        Cues::ALL,
        true,
        None,
        None,
    );
    let red = Color::rgb(255, 0, 0).argb();
    assert_eq!(c.get(14 + 3, 33 + 25), red);
    assert_eq!(c.get(14 + 8, 33 + 22), Color::rgb(255, 255, 255).argb());
    assert_ne!(c.get(14 + 3, 33 + 18), red);
}

#[test]
fn disabled_button_is_inert() {
    let mut d = log_off();
    assert!(!d.buttons[0].enabled);
    assert_eq!(d.press(0), Outcome::Nothing);
    assert_eq!(
        d.key(Key::Edit(EditKey::Insert("s".into()))),
        Outcome::Nothing
    );
    assert_eq!(d.press(1), Outcome::Act(Action::Lock));
    assert_eq!(d.press(2), Outcome::Act(Action::Exit));
    assert_eq!(d.press(3), Outcome::Close);
}

/// The id of the button `d`'s form has focused.
fn focused(d: &Dialog) -> Option<&'static str> {
    let form = d.form()?.open_page();
    form.focus().map(|i| form.items[i].id)
}

#[test]
fn keys_move_the_focus_along_a_message_boxs_buttons() {
    let (theme, text) = (Theme::default(), tahoma());
    let mut d = Dialog::end_program("foot", crate::hang::Proc::bare(4321));
    d.fit(&theme, &text, 1);
    assert_eq!(focused(&d), Some("btn1"), "Cancel has the focus at first");
    assert_eq!(d.key(Key::Tab { back: false }), Outcome::Redraw);
    assert_eq!(focused(&d), Some("btn0"), "Tab wraps round to End Now");
    assert_eq!(d.key(Key::Tab { back: true }), Outcome::Redraw);
    assert_eq!(focused(&d), Some("btn1"), "Shift+Tab wraps back to Cancel");
    d.key(Key::Right);
    assert_eq!(focused(&d), Some("btn1"), "Right stops at Cancel");
    d.key(Key::Left);
    assert_eq!(focused(&d), Some("btn0"));
    d.key(Key::Up);
    assert_eq!(focused(&d), Some("btn0"), "Up stops at End Now");
    // The view sends Left and Right as editing keys.
    let right = EditKey::Right {
        select: false,
        word: false,
    };
    d.key(Key::Edit(right));
    assert_eq!(focused(&d), Some("btn1"), "Right moves on to Cancel");
    let left = EditKey::Left {
        select: false,
        word: false,
    };
    d.key(Key::Edit(left));
    assert_eq!(focused(&d), Some("btn0"), "Left moves back to End Now");
    let (t, focus) = tree_of(&d);
    let node = t.get(focus).unwrap();
    assert_eq!(node.label(), Some("End Now"));
    assert_eq!(
        node.role(),
        reprisekit::access::accesskit::Role::DefaultButton,
        "a reader hears the focused button as the default"
    );
    let ends = Outcome::EndProgram(crate::hang::Proc::bare(4321));
    assert_eq!(d.key(Key::Enter), ends);
    d.key(Key::Right);
    assert_eq!(d.key(Key::Edit(EditKey::Insert("e".into()))), ends, "E");

    let mut aid = Dialog::key_aid_prompt(crate::keyfilter::Aid::StickyKeys, false);
    aid.fit(&theme, &text, 1);
    aid.key(Key::Tab { back: true });
    assert_eq!(
        focused(&aid),
        Some("btn1"),
        "Shift+Tab skips the greyed Settings..."
    );
}

#[test]
fn space_presses_a_message_boxs_focused_button() {
    let space = || Key::Edit(EditKey::Insert(" ".into()));
    let (theme, text) = (Theme::default(), tahoma());
    let box_ = || {
        let mut d = Dialog::end_program("foot", crate::hang::Proc::bare(4321));
        d.fit(&theme, &text, 1);
        d
    };
    assert_eq!(box_().key(space()), Outcome::Close, "Space presses Cancel");
    let mut d = box_();
    d.key(Key::Tab { back: false });
    assert_eq!(
        d.key(space()),
        Outcome::EndProgram(crate::hang::Proc::bare(4321))
    );
    let mut d = box_();
    d.key(Key::Tab { back: false });
    assert_eq!(
        d.key(Key::Space),
        Outcome::EndProgram(crate::hang::Proc::bare(4321))
    );

    let mut run = Dialog::run(&[]);
    run.fit(&Theme::default(), &tahoma(), 1);
    assert_eq!(run.key(space()), Outcome::Redraw);
    let field = run.field_edit();
    assert_eq!(field.map(|e| e.text()), Some(" "));
}

#[test]
fn end_program_lays_out_its_template() {
    let theme = Theme::default();
    let text = tahoma();
    let mut d = Dialog::end_program("signal-desktop", crate::hang::Proc::bare(4321));
    assert_eq!(d.title, "End Program - signal-desktop");
    let l = laid(&theme, &text, &mut d);
    assert_eq!(l.size, (354, 243));
    assert_eq!(l.icon.unwrap(), Rect::new(13, 32, 32, 32));
    let tops: Vec<i32> = l.lines.iter().map(|(r, _)| r.y).collect();
    assert_eq!(tops, vec![35, 74, 87, 120, 133]);
    assert!(l.lines.iter().all(|(r, _)| r.x == 58 && r.right() == 336));
    assert_eq!(l.lines[0].1, "This program has stopped responding.");
    assert_eq!(
        l.buttons,
        vec![Rect::new(188, 204, 69, 23), Rect::new(266, 204, 69, 23),]
    );
    assert_eq!(d.key(Key::Enter), Outcome::Close);
    assert_eq!(d.key(Key::Escape), Outcome::Close);
    assert_eq!(
        click_button(&mut d, &l, 0, &text),
        Outcome::EndProgram(crate::hang::Proc::bare(4321))
    );
}

#[test]
fn only_end_program_has_a_taskbar_button() {
    assert!(Dialog::end_program("foot", crate::hang::Proc::bare(4321)).on_taskbar());
    assert!(!Dialog::run(&[]).on_taskbar());
    assert!(!log_off().on_taskbar());
    assert!(!Dialog::error("Title", "Text".into()).on_taskbar());
}

/// The advances a second dialog font gives at 11 px where they differ
/// from the UI font's, for tests that stand a stub in for it: a wider
/// E and N than the default UI face's.
fn shell_dlg_advance(c: char) -> i32 {
    match c {
        'E' => 7,
        'N' | 'w' => 8,
        ' ' | 'i' | 'l' | '.' | ',' => 3,
        _ => 6,
    }
}

#[test]
fn end_program_sets_its_text_and_buttons_in_the_second_dialog_font() {
    let theme = Theme::default();
    let text = TextRenderer::load(&FontConfig::default())
        .with_shell_dlg(TextRenderer::stub(11, shell_dlg_advance));
    let mut d = Dialog::end_program("signal-desktop", crate::hang::Proc::bare(4321));
    let l = laid(&theme, &text, &mut d);
    assert_eq!(d.form().unwrap().open_page().font, DialogFont::ShellDlg);
    assert_eq!(l.size, (354, 243));
    let second = text.dialog(DialogFont::ShellDlg);
    assert_eq!(second.measure("End Now", false, 11), 44);
    let width = 354 - 18 - 58;
    let want = wrap(second, &d.text, width, 11);
    let got: Vec<&str> = l.lines.iter().map(|(_, s)| s.as_str()).collect();
    assert_eq!(
        got,
        want.iter()
            .filter(|s| !s.text.is_empty())
            .map(|s| &*s.text)
            .collect::<Vec<_>>()
    );
    assert!(l.lines.iter().all(|(r, _)| r.x == 57), "{:?}", l.lines);
    let ui = laid(
        &theme,
        &TextRenderer::load(&FontConfig::default()),
        &mut d.clone(),
    );
    assert!(ui.lines.iter().all(|(r, _)| r.x == 58), "{:?}", ui.lines);
    assert_eq!(l.buttons[0], Rect::new(188, 204, 69, 23));
    let c = draw_at(
        &theme,
        &text,
        &l,
        None,
        None,
        &d,
        None,
        Cues::NONE,
        true,
        None,
        None,
    );
    let b = l.buttons[0].inset(3);
    let pens: Vec<i32> = (b.x..b.right())
        .filter(|&x| (b.y..b.bottom()).any(|y| c.get(x, y) == 0xFF00_0000))
        .map(|x| x - l.buttons[0].x)
        .collect();
    assert_eq!(pens, vec![12, 19, 25, 34, 42, 48]);
}

#[test]
fn a_key_aid_prompt_asks_on_its_fixed_template() {
    use crate::keyfilter::Aid;
    let theme = Theme::default();
    let text = tahoma();
    for (aid, lines) in [
        (Aid::StickyKeys, 6),
        (Aid::SlowKeys, 7),
        (Aid::MouseKeys, 6),
    ] {
        let mut d = Dialog::key_aid_prompt(aid, true);
        assert_eq!(d.title, aid.name());
        assert_eq!(d.placement, Placement::CenterAs(180));
        let l = laid(&theme, &text, &mut d);
        let h = if lines == 7 { 176 } else { 163 };
        assert_eq!(l.size, (410, h), "{aid:?}: a line more for a seventh line");
        assert_eq!(l.icon, None);
        assert_eq!(l.lines.len(), lines, "{aid:?}: {:?}", l.lines);
        assert_eq!(l.lines[0].0, Rect::new(18, 30, 374, LINE_H));
        assert_eq!(l.lines[1].0.y, 43);
        let y = h - 34;
        assert_eq!(
            l.buttons,
            vec![
                Rect::new(78, y, 75, 23),
                Rect::new(165, y, 75, 23),
                Rect::new(252, y, 75, 23),
            ]
        );
        assert_eq!(d.key(Key::Enter), Outcome::TurnOn(aid));
        assert_eq!(d.key(Key::Escape), Outcome::Close);
        assert_eq!(click_button(&mut d, &l, 1, &text), Outcome::Close);
        let settings = Outcome::Spawn(aid.settings_argv().join(" "));
        assert_eq!(click_button(&mut d, &l, 2, &text), settings);
    }
}

#[test]
fn the_high_contrast_prompt_asks_on_the_key_aid_template() {
    let (theme, text) = (Theme::default(), tahoma());
    for on in [true, false] {
        let mut d = Dialog::high_contrast_prompt(on, true);
        assert_eq!(d.title, "High Contrast");
        assert_eq!(d.placement, Placement::CenterAs(180));
        let l = laid(&theme, &text, &mut d);
        let h = if l.lines.len() == 7 { 176 } else { 163 };
        assert_eq!(l.size, (410, h), "a line more for a seventh line");
        assert_eq!(d.key(Key::Enter), Outcome::HighContrast(on));
        assert_eq!(d.key(Key::Escape), Outcome::Close);
        let settings = Outcome::Spawn(
            "reprise-settings --page text-and-keys --focus high_contrast_shortcut".into(),
        );
        assert_eq!(click_button(&mut d, &l, 2, &text), settings);
    }
    let mut d = Dialog::high_contrast_prompt(true, false);
    let l = laid(&theme, &text, &mut d);
    assert!(!d.message_buttons()[2].1, "Settings... is greyed");
    assert_eq!(click_button(&mut d, &l, 2, &text), Outcome::Nothing);
}

#[test]
fn the_login_screens_high_contrast_prompt_leaves_out_the_shortcut_setting() {
    for on in [true, false] {
        let d = Dialog::high_contrast_prompt(on, false);
        assert!(
            !d.text.contains("Settings") && !d.text.contains("turn off this shortcut"),
            "no line points at the greyed Settings..., got {:?}",
            d.text
        );
        assert!(d.text.contains("Super, Alt and H"), "{:?}", d.text);
    }
}

#[test]
fn the_login_screens_key_aid_prompts_leave_out_the_shortcut_setting() {
    use crate::keyfilter::Aid;
    for aid in [Aid::StickyKeys, Aid::SlowKeys, Aid::MouseKeys] {
        let d = Dialog::key_aid_prompt(aid, false);
        assert!(
            !d.text.contains("Settings") && !d.text.contains("turn off this shortcut"),
            "no line points at the greyed Settings..., got {:?}",
            d.text
        );
        assert!(
            d.text.contains("To leave it off, click No."),
            "{:?}",
            d.text
        );
        let session = Dialog::key_aid_prompt(aid, true);
        assert!(
            session
                .text
                .ends_with("To turn off this shortcut, click Settings..."),
            "{:?}",
            session.text
        );
    }
}

/// Every key aid prompt keeps the same room between its last line and its button band at 100%
/// and 150% text, however many lines its text wraps to.
#[test]
fn a_key_aid_prompts_last_line_keeps_its_margin_over_the_band() {
    use crate::keyfilter::Aid;
    use reprisekit::controls::form::BAND_ABOVE;
    let text = tahoma();
    for pct in [100, 150] {
        let theme = Theme::default().with_text_size(pct);
        let gaps: Vec<i32> = [Aid::StickyKeys, Aid::SlowKeys, Aid::MouseKeys]
            .into_iter()
            .map(|aid| {
                let l = laid(&theme, &text, &mut Dialog::key_aid_prompt(aid, true));
                let last = l.lines.last().unwrap().0;
                l.buttons[0].y - BAND_ABOVE - last.bottom()
            })
            .collect();
        let want = theme.text.len(LINE_H) - BAND_ABOVE + theme.text.len(8);
        assert!(
            gaps.iter().all(|&g| (g - want).abs() <= 1),
            "{pct}%: a line and the 8 px gap under the last line, less the band: {gaps:?}"
        );
    }
}

#[test]
fn a_key_aid_prompt_without_settings_greys_settings_and_leaves_s_inert() {
    use crate::keyfilter::Aid;
    let (theme, text) = (Theme::default(), tahoma());
    let mut d = Dialog::key_aid_prompt(Aid::StickyKeys, false);
    let l = laid(&theme, &text, &mut d);
    let (label, live, _) = &d.message_buttons()[2];
    assert_eq!(label, "&Settings...");
    assert!(!live, "Settings... is greyed");
    assert_eq!(click_button(&mut d, &l, 2, &text), Outcome::Nothing);
    assert_eq!(
        d.key(Key::Edit(EditKey::Insert("s".into()))),
        Outcome::Nothing
    );
    assert_eq!(d.key(Key::Enter), Outcome::TurnOn(Aid::StickyKeys));
}

#[test]
fn the_script_question_cancels_on_enter_and_offers_both_ways_to_run_and_notepad() {
    use reprisefs::program::{Asked, Program, Question, ScriptOpen};
    let path = std::path::PathBuf::from("/home/u/setup.sh");
    let q = Question::new(&path, Asked::Script);
    let mut d = Dialog::ask_run(path.clone(), ScriptOpen::Terminal, Program::Script, &q);
    let (theme, text) = (Theme::default(), tahoma());
    let l = laid(&theme, &text, &mut d);
    let buttons = d.message_buttons();
    let labels: Vec<&str> = buttons.iter().map(|b| b.0.as_str()).collect();
    assert_eq!(
        labels,
        ["Run in &Terminal", "&Run", "Open in &Notepad", "Cancel"]
    );
    assert_eq!(d.key(Key::Enter), Outcome::Close, "Cancel is the default");
    let runs = [Some(ScriptOpen::Terminal), Some(ScriptOpen::Run), None];
    for (i, run) in runs.into_iter().enumerate() {
        assert_eq!(
            click_button(&mut d, &l, i, &text),
            Outcome::Script {
                path: path.clone(),
                run,
                program: Program::Script,
                how: q.answered(),
            }
        );
    }
    assert_eq!(d.key(Key::Escape), Outcome::Close);
}

#[test]
fn the_program_question_offers_run_or_cancel_with_cancel_on_enter() {
    use reprisefs::program::{Asked, Program, Question, ScriptOpen};
    let path = std::path::PathBuf::from("/media/u/STICK/setup.exe");
    let q = Question::new(&path, Asked::Binary);
    let mut binary = Dialog::ask_run(path.clone(), ScriptOpen::Run, Program::Binary, &q);
    let wine = Some("wine.desktop".parse().unwrap());
    let mut typed = Dialog::ask_open(path.clone(), wine, true, &q);
    let (theme, text) = (Theme::default(), tahoma());
    let mut ls = Vec::new();
    for d in [&mut binary, &mut typed] {
        ls.push(laid(&theme, &text, d));
        let buttons = d.message_buttons();
        let labels: Vec<&str> = buttons.iter().map(|b| b.0.as_str()).collect();
        assert_eq!(labels, ["&Run", "Cancel"]);
        assert!(d.text.contains("is a program"), "{}", d.text);
        assert_eq!(d.key(Key::Enter), Outcome::Close, "Cancel is the default");
    }
    assert_eq!(
        click_button(&mut binary, &ls[0], 0, &text),
        Outcome::Script {
            path: path.clone(),
            run: Some(ScriptOpen::Run),
            program: Program::Binary,
            how: q.answered(),
        }
    );
    assert_eq!(
        click_button(&mut typed, &ls[1], 0, &text),
        Outcome::OpenRunnable {
            path,
            with: Some("wine.desktop".parse().unwrap()),
            recent: true,
            how: q.answered(),
        }
    );
}

/// A press on a box's button moves the focus and the default ring to it. Dragged off and let go,
/// it acts on nothing and keeps them: Enter presses it and a reader hears it as the default.
#[test]
fn a_press_moves_the_focus_and_default_to_the_pressed_button() {
    use reprisekit::access::accesskit::Role;
    let path = std::path::PathBuf::from("/d/a.iso");
    let (theme, text) = (Theme::default(), tahoma());
    let mut d = Dialog::ask_mount(path.clone());
    let l = laid(&theme, &text, &mut d);
    assert_eq!(focused(&d), Some("btn1"), "Cancel starts as the default");
    let r = l.buttons[0];
    let hit = l.hit(&d, r.x + 2, r.y + 2, &text, theme.fonts.size_px);
    d.click(hit, false);
    assert_eq!(focused(&d), Some("btn0"), "the held Mount has the ring");
    d.hover(None, (0, 0), true);
    assert_eq!(d.release(None), Outcome::Redraw);
    let (t, focus) = tree_of(&d);
    let mount = t.get(focus).unwrap();
    assert_eq!(mount.label(), Some("Mount"));
    assert_eq!(mount.role(), Role::DefaultButton);
    let cancel = t
        .nodes()
        .find(|(_, n)| n.label() == Some("Cancel"))
        .unwrap();
    assert_eq!(cancel.1.role(), Role::Button);
    assert_eq!(d.key(Key::Enter), Outcome::MountImage(path));
}

#[test]
fn enter_on_the_new_ending_question_presses_no() {
    let path = std::path::PathBuf::from("/d/Sunset.png");
    let typed = "Sunset.txt".to_string();
    let mut d = Dialog::ask_new_ending(path.clone(), typed.clone(), typed.clone(), ".png");
    laid(&Theme::default(), &tahoma(), &mut d);
    let no = Outcome::RetypeName { path, typed };
    assert_eq!(d.key(Key::Enter), no);
    assert_eq!(d.key(Key::Escape), no);
    assert_eq!(d.dismiss(), no, "the close box");
}

#[test]
fn the_undo_erase_questions_yes_undoes_again_deleting_the_item() {
    let mut undos = reprisefs::undo::UndoStack::default();
    undos.push(reprisefs::undo::Undoable::New("/d/New".into(), None));
    let taken = undos.take().unwrap();
    let entry = undos.put_back(taken, 0, None).unwrap();
    let mut d = Dialog::ask_undo_erase("Delete it?".into(), entry);
    assert_eq!(d.answers()[1], Outcome::Close, "No keeps the entry");
    d.fit(&Theme::default(), &tahoma(), 1);
    assert_eq!(d.key(Key::Enter), Outcome::UndoErase(entry));
}

/// In Run a press on a button takes the focus from the field, as Tab would; let go off it, Enter
/// presses that button.
#[test]
fn a_press_on_runs_button_takes_the_focus_from_the_field() {
    let (theme, text) = (Theme::default(), tahoma());
    let mut d = Dialog::run(&history());
    let l = laid(&theme, &text, &mut d);
    let r = l.buttons[1];
    d.click(
        l.hit(&d, r.x + 2, r.y + 2, &text, theme.fonts.size_px),
        false,
    );
    assert_eq!(focused(&d), Some("btn1"));
    d.hover(None, (0, 0), true);
    assert_eq!(d.release(None), Outcome::Redraw);
    assert_eq!(focused(&d), Some("btn1"));
    assert_eq!(d.key(Key::Enter), Outcome::Close);
}

/// A press on a greyed button holds nothing and leaves the focus where it was.
#[test]
fn a_press_on_a_greyed_button_keeps_the_focus() {
    let (theme, text) = (Theme::default(), tahoma());
    let mut d = Dialog::key_aid_prompt(crate::keyfilter::Aid::StickyKeys, false);
    let l = laid(&theme, &text, &mut d);
    let r = l.buttons[2];
    d.click(
        l.hit(&d, r.x + 2, r.y + 2, &text, theme.fonts.size_px),
        false,
    );
    assert_eq!(focused(&d), Some("btn0"));
}

#[test]
fn enter_on_the_session_end_list_shows_the_row_and_elsewhere_cancels() {
    use reprisekit::controls::endsession::{self, Choice};
    let text = TextRenderer::load(&FontConfig::default());
    let t = Theme::default();
    let fields = endsession::Fields {
        goal: endsession::Goal::LogOff,
        rows: vec![endsession::Row {
            name: "Untitled - Notepad".into(),
            reason: "The text has unsaved changes".into(),
        }],
        icon: None,
        critical: false,
        unchecked: false,
        closed: endsession::Closed::None,
        room: None,
    };
    let mut d = Dialog::end_session(&fields, &text, t.fonts.size_px, t.text);
    assert_eq!(d.key(Key::Enter), Outcome::SessionEnd(Choice::Cancel));
    d.form_mut().unwrap().form.focus_id(endsession::LIST);
    assert_eq!(d.key(Key::Enter), Outcome::SessionEnd(Choice::Show(0)));
}
