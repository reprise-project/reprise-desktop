use super::*;
use reprisekit::access::accesskit::Role;
use reprisekit::interface::Interface;
use reprisekit::interfaces::theme_for;
use reprisekit::powerpanel::Updates;

fn fitted(mut d: Dialog, theme: &Theme) -> Dialog {
    let text = TextRenderer::load(&theme.fonts);
    d.fit(theme, &text, 1);
    d
}

fn classic(d: Dialog) -> Dialog {
    fitted(d, &Theme::default())
}

fn is_classic_box(d: &Dialog) -> bool {
    matches!(d.form().map(|f| &f.kind), Some(FormKind::Power(_)))
}

#[test]
fn under_classic_the_panels_and_the_login_box_are_classic_boxes() {
    let schemes = ["Reprise Standard", "High Contrast Black", "Dracula"];
    for scheme in schemes {
        let theme = Theme {
            colors: reprisekit::schemes::scheme(scheme).unwrap(),
            ..Theme::default()
        };
        for (d, title) in [
            (turn_off(), "Shut Down Reprise"),
            (log_off(), "Log Off Reprise"),
            (Dialog::greeter_turn_off(), "Shut Down Reprise"),
        ] {
            let d = fitted(d, &theme);
            assert!(is_classic_box(&d), "{scheme} {title}");
            assert_eq!(d.title, title);
            let l = DialogLayout::compute(&theme, &d);
            assert!(l.frame.is_some() && l.power.is_none(), "{scheme} {title}");
            assert!(l.icon.is_some(), "{scheme} {title}: the picture's slot");
        }
    }
    let blue = classic(turn_off().always_blue());
    assert!(
        !is_classic_box(&blue),
        "a panel that is always Blue stays Blue"
    );
    assert_eq!(blue.title, "Turn Off Computer");
}

#[test]
fn blue_and_glass_keep_their_panels_and_a_look_change_takes_the_box_away() {
    for i in [Interface::Blue, Interface::Glass] {
        let theme = theme_for(i);
        let d = fitted(classic(turn_off()), &theme);
        assert!(!is_classic_box(&d), "{i:?}");
        assert_eq!(d.title, "Turn Off Computer", "{i:?}");
        let l = DialogLayout::compute(&theme, &d);
        assert!(l.icon.is_none(), "{i:?}: no box picture");
    }
}

#[test]
fn the_classic_box_answers_as_the_panel_does() {
    let mut t = classic(turn_off());
    assert_eq!(
        t.clone().key(Key::Enter),
        Outcome::EndSession(Goal::TurnOff, "systemctl poweroff".into())
    );
    assert_eq!(t.key(Key::Down), Outcome::Redraw);
    assert_eq!(
        t.key(Key::Enter),
        Outcome::EndSession(Goal::Restart, "systemctl reboot".into())
    );
    t.key(Key::Up);
    t.key(Key::Up);
    assert_eq!(
        t.clone().key(Key::Enter),
        Outcome::Hibernate("systemctl hibernate".into())
    );
    t.key(Key::Up);
    assert_eq!(
        t.key(Key::Enter),
        Outcome::StandBy("systemctl suspend".into())
    );
    assert_ne!(t.key(Key::Access('h')), Outcome::Close, "Help does nothing");
    assert_eq!(t.key(Key::Escape), Outcome::Close);
    assert_eq!(
        classic(log_off()).key(Key::Enter),
        Outcome::Act(Action::Exit)
    );
    use repriselogin::greeter::PowerAction;
    let mut g = classic(Dialog::greeter_turn_off());
    assert_eq!(
        g.key(Key::Enter),
        Outcome::GreeterPower(PowerAction::PowerOff)
    );
    g.key(Key::Down);
    assert_eq!(
        g.key(Key::Enter),
        Outcome::GreeterPower(PowerAction::Reboot)
    );
}

#[test]
fn the_classic_box_takes_clicks_on_its_buttons() {
    let theme = Theme::default();
    let text = TextRenderer::load(&theme.fonts);
    let px = theme.fonts.size_px;
    let mut d = classic(turn_off());
    let l = DialogLayout::compute(&theme, &d);
    let at = |d: &Dialog, id: &str| {
        let r = d.form().unwrap().form.rect(id).unwrap();
        (r.x + r.width / 2, r.y + r.height / 2)
    };
    let (x, y) = at(&d, reprisekit::controls::powerbox::OK);
    let hit = l.hit(&d, x, y, &text, px);
    assert!(matches!(hit, Some(DialogHit::Control(_))));
    d.click(hit, false);
    assert_eq!(
        d.release(hit),
        Outcome::EndSession(Goal::TurnOff, "systemctl poweroff".into())
    );
    let (x, y) = at(&d, reprisekit::controls::powerbox::CANCEL);
    let hit = l.hit(&d, x, y, &text, px);
    assert!(d.cancels(hit));
}

#[test]
fn the_classic_box_keeps_its_choice_and_check_box_through_a_refit() {
    let mut d = classic(turn_off());
    assert!(d.offer_updates(true, false));
    let theme = Theme::default();
    d = fitted(d, &theme);
    assert_eq!(
        d.updates(),
        Updates::Install,
        "checked from the first frame"
    );
    d.key(Key::Down);
    assert_eq!(d.key(Key::Access('p')), Outcome::Redraw);
    assert_eq!(d.updates(), Updates::Skip, "unticked");
    assert!(d.offer_restart_into(true));
    d = fitted(d, &theme);
    let l = DialogLayout::compute(&theme, &d);
    assert!(d.restart_into_at(&l).is_some());
    assert_eq!(d.key(Key::Access('i')), Outcome::RestartInto { keys: true });
    d.key(Key::Access('w'));
    assert_eq!(
        d.key(Key::Enter),
        Outcome::EndSessionUpdates {
            goal: Goal::Restart,
            cmd: "systemctl reboot".into(),
            updates: Updates::Skip,
        },
        "Restart stays picked, the box unticked"
    );
    let blue = fitted(d, &theme_for(Interface::Blue));
    assert_eq!(
        blue.updates(),
        Updates::Skip,
        "the panel takes the check box"
    );
    assert_eq!(
        blue.clone().press(2),
        Outcome::EndSessionUpdates {
            goal: Goal::Restart,
            cmd: "systemctl reboot".into(),
            updates: Updates::Skip,
        },
        "and its Restart button too"
    );
}

#[test]
fn every_control_of_the_classic_box_is_in_the_reader_tree() {
    let mut d = turn_off();
    d.offer_updates(true, false);
    d.offer_restart_into(true);
    let (tree, focus) = tree_of(&d);
    let nodes: Vec<_> = tree.nodes().map(|(_, n)| n).collect();
    let named = |role: Role, label: &str| {
        nodes
            .iter()
            .any(|n| n.role() == role && n.label().is_some_and(|l| l.contains(label)))
    };
    assert!(named(
        Role::ComboBox,
        "What do you want the computer to do?"
    ));
    assert!(named(Role::CheckBox, "Install updates"));
    assert!(named(Role::DefaultButton, "OK"));
    for b in ["Cancel", "Help", "Restart Into..."] {
        assert!(named(Role::Button, b), "{b}");
    }
    let focused = tree.nodes().find(|(id, _)| *id == focus).map(|(_, n)| n);
    assert_eq!(
        focused.map(|n| n.role()),
        Some(Role::ComboBox),
        "the list has the focus"
    );
}

#[test]
fn the_classic_box_hands_the_focus_on_when_a_focused_button_or_check_box_goes() {
    use reprisekit::controls::powerbox::{CHOICE, RESTART_INTO, UPDATES};
    let theme = Theme::default();
    let focused = |d: &Dialog, id: &str| {
        let f = &d.form().unwrap().form;
        f.focus().is_some() && f.focus() == f.index_of(id)
    };
    let mut d = classic(turn_off());
    assert!(d.offer_restart_into(true));
    d = fitted(d, &theme);
    d.form_mut().unwrap().form.focus_id(RESTART_INTO);
    assert!(focused(&d, RESTART_INTO));
    assert!(d.offer_restart_into(false));
    d = fitted(d, &theme);
    assert!(focused(&d, CHOICE), "Restart Into... went: the list");
    assert!(d.offer_updates(true, false));
    d = fitted(d, &theme);
    d.form_mut().unwrap().form.focus_id(UPDATES);
    assert!(focused(&d, UPDATES));
    assert!(d.offer_updates(false, false));
    d = fitted(d, &theme);
    assert!(focused(&d, CHOICE), "Install updates went: the list");
}

#[test]
fn the_classic_boxs_symbolic_picture_reads_on_a_dark_high_contrast_face() {
    for scheme in ["High Contrast #1", "High Contrast Black"] {
        let theme = Theme {
            colors: reprisekit::schemes::scheme(scheme).unwrap(),
            ..Theme::default()
        };
        let face = theme.colors.button_face;
        let text = TextRenderer::load(&theme.fonts);
        for (d, name) in [(turn_off(), "turn off"), (log_off(), "log off")] {
            let d = fitted(d, &theme);
            let l = DialogLayout::compute(&theme, &d);
            let mut glyph = Canvas::new(32, 32);
            glyph.fill_rect(Rect::new(4, 4, 24, 24), Color::rgb(0x2E, 0x34, 0x36));
            let c = draw_at(
                &theme,
                &text,
                &l,
                Some(&glyph),
                None,
                &d,
                Lit::default(),
                Cues::NONE,
                true,
                None,
                None,
            );
            let r = l.icon.expect("the picture's slot");
            let readable = (r.y..r.bottom())
                .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
                .filter(|&(x, y)| {
                    let p = c.get(x, y);
                    Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8).contrast(face) >= 3.0
                })
                .count();
            assert_eq!(
                readable,
                24 * 24,
                "{scheme} {name}: every pixel of the picture reads at 3:1 on the face"
            );
        }
    }
}
