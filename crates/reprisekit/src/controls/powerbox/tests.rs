use super::*;
use crate::controls::form::Key;
use crate::pins::fnv;
use crate::powerpanel::{First, Leave, UpdatesBox};
use crate::theme::Theme;

fn rend() -> (TextRenderer, u32) {
    let theme = Theme::default();
    (TextRenderer::load(&theme.fonts), theme.fonts.size_px)
}

fn turn_off() -> Panel {
    Panel::turn_off(First::StandBy {
        live: true,
        hibernate: true,
    })
}

fn login() -> Panel {
    Panel::turn_off(First::StandBy {
        live: false,
        hibernate: false,
    })
}

fn log_off() -> Panel {
    Panel::log_off(Leave::SwitchUser { live: true })
}

fn built(f: &Fields) -> Form {
    let (text, px) = rend();
    form(f, &text, px, TextUnits::ONE, 1)
}

fn tip(f: &Form) -> Vec<String> {
    match &f.item(TIP).unwrap().control {
        form::Control::Lines(l) => l.clone(),
        other => panic!("the description is lines, not {other:?}"),
    }
}

#[test]
fn the_box_offers_what_the_panel_offers_with_its_focused_choice_picked() {
    let f = Fields::of(&turn_off());
    use Choice::*;
    assert_eq!(f.choices, [StandBy, Hibernate, TurnOff, Restart]);
    assert_eq!(f.choices[f.selected], TurnOff);
    assert!(!f.log_off);
    assert_eq!(f.title(), "Shut Down Reprise");
    let f = Fields::of(&login());
    assert_eq!(
        f.choices,
        [TurnOff, Restart],
        "a greyed Stand By is left out"
    );
    assert_eq!(f.choices[f.selected], TurnOff);
    let f = Fields::of(&Panel::turn_off(First::Disconnect));
    assert_eq!(f.choices, [Disconnect, TurnOff, Restart]);
    assert_eq!(f.choices[f.selected], Disconnect);
    let f = Fields::of(&log_off());
    assert_eq!(f.choices, [SwitchUser, Lock, LogOff]);
    assert_eq!(f.choices[f.selected], LogOff);
    assert!(f.log_off);
    assert_eq!(f.title(), "Log Off Reprise");
    let mut p = turn_off();
    p.restart_into = true;
    p.updates = Some(UpdatesBox {
        checked: true,
        touched: false,
    });
    let f = Fields::of(&p);
    assert_eq!(f.updates, Some(true));
    assert_eq!(f.restart_into, Some(false), "greyed while updates install");
}

#[test]
fn ok_and_enter_go_with_the_picked_choice_and_help_answers_nothing() {
    let fields = Fields::of(&turn_off());
    let mut f = built(&fields);
    let ch = &fields.choices;
    assert_eq!(f.focus().map(|i| f.items[i].id), Some(CHOICE));
    assert_eq!(f.default_button().map(|i| f.items[i].id), Some(OK));
    assert_eq!(
        answer(&f, ch, &Event::Default),
        Some(Answer::Go(Choice::TurnOff))
    );
    assert_eq!(f.key(Key::Down), Event::Changed(CHOICE));
    assert_eq!(
        answer(&f, ch, &Event::Pressed(OK)),
        Some(Answer::Go(Choice::Restart))
    );
    assert_eq!(
        answer(&f, ch, &Event::Pressed(CANCEL)),
        Some(Answer::Cancel)
    );
    assert_eq!(answer(&f, ch, &Event::Cancel), Some(Answer::Cancel));
    assert_eq!(
        answer(&f, ch, &Event::Pressed(RESTART_INTO)),
        Some(Answer::RestartInto)
    );
    let help = f.key(Key::Access('h'));
    assert_eq!(help, Event::Pressed(HELP));
    assert_eq!(answer(&f, ch, &help), None);
}

#[test]
fn the_description_follows_the_picked_choice() {
    let fields = Fields::of(&turn_off());
    let mut f = built(&fields);
    assert_eq!(tip(&f), [Choice::TurnOff.tip()]);
    f.key(Key::Up);
    assert!(sync(&mut f, &fields.choices));
    assert_eq!(tip(&f), [Choice::Hibernate.tip()]);
    assert!(!sync(&mut f, &fields.choices), "already in step");
}

#[test]
fn tab_walks_the_list_the_check_box_and_the_buttons_and_the_prompt_key_takes_the_list() {
    let mut p = turn_off();
    p.restart_into = true;
    p.updates = Some(UpdatesBox {
        checked: false,
        touched: false,
    });
    let mut f = built(&Fields::of(&p));
    let mut order = Vec::new();
    for _ in 0..6 {
        order.push(f.focus().map(|i| f.items[i].id).unwrap());
        f.key(Key::Tab { back: false });
    }
    assert_eq!(
        order,
        [CHOICE, UPDATES, RESTART_INTO, OK, CANCEL, HELP],
        "reading order"
    );
    assert_eq!(
        f.focus().map(|i| f.items[i].id),
        Some(CHOICE),
        "round again"
    );
    f.focus_id(OK);
    f.key(Key::Access('w'));
    assert_eq!(f.focus().map(|i| f.items[i].id), Some(CHOICE));
    assert_eq!(f.key(Key::Access('p')), Event::Changed(UPDATES));
    assert_eq!(f.checked(UPDATES), Some(true));
    assert!(sync(&mut f, &Fields::of(&p).choices));
    assert!(
        matches!(
            f.item(RESTART_INTO).unwrap().control,
            form::Control::Button { enabled: false, .. }
        ),
        "Restart Into... greys while updates install"
    );
}

#[test]
fn the_box_lays_out_on_its_grid() {
    let (text, px) = rend();
    let mut p = turn_off();
    p.restart_into = true;
    let fields = Fields::of(&p);
    let (w, h) = client(&fields, &text, px, TextUnits::ONE, 1);
    assert_eq!(w, 360);
    let f = built(&fields);
    let r = |id: &str| f.item(id).expect("the item exists").rect;
    assert_eq!((r(ICON).x, r(ICON).y), (14, 14));
    assert_eq!((r(PROMPT).x, r(PROMPT).y), (62, 16));
    assert_eq!(r(CHOICE).x, 62);
    assert_eq!(r(CHOICE).right(), w - 11, "the list fills the column");
    assert!(r(TIP).y >= r(CHOICE).bottom() + 8);
    let (ok, cancel, help) = (r(OK), r(CANCEL), r(HELP));
    assert_eq!((help.right(), help.bottom()), (w - 11, h - 11));
    assert_eq!(ok.right() + 6, cancel.x);
    assert_eq!(cancel.right() + 6, help.x);
    assert_eq!((ok.width, ok.height), (75, 23));
    let into = r(RESTART_INTO);
    assert_eq!((into.x, into.y), (11, ok.y));
    assert!(into.right() < ok.x, "Restart Into... keeps clear of OK");
    assert!(ok.y >= r(TIP).bottom() + 14);
}

#[test]
fn the_description_keeps_room_for_the_longest_choice() {
    let (text, px) = rend();
    let fields = Fields::of(&turn_off());
    let f = built(&fields);
    let room = f.item(TIP).unwrap().rect.height / LINE_H;
    let col = W - TEXT_X - MARGIN;
    for c in &fields.choices {
        let rows = crate::text::wrap(&text, &c.tip(), col, px).len() as i32;
        assert!(rows <= room, "{c:?}: {rows} rows in {room}");
    }
}

#[test]
fn the_description_keeps_room_for_the_longest_choice_as_each_scale_and_text_size_wraps_it() {
    let fields = Fields::of(&turn_off());
    for pct in [100, 125, 150, 200] {
        let theme = Theme::default().with_text_size(pct);
        let text = TextRenderer::load(&theme.fonts);
        let (px, u) = (theme.fonts.size_px, theme.text);
        for s in [1, 2] {
            let f = form(&fields, &text, px, u, s);
            let room = f.item(TIP).unwrap().rect.height / LINE_H;
            let col = u.len(W - TEXT_X - MARGIN) * s;
            for c in &fields.choices {
                let rows = crate::text::wrap(&text, &c.tip(), col, px * s as u32).len() as i32;
                assert!(rows <= room, "{pct}% at {s}x, {c:?}: {rows} rows in {room}");
            }
        }
    }
}

/// The three boxes in Classic's default scheme, a High Contrast one and a dark one.
#[test]
fn the_boxes_pin_in_each_scheme_family_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut updates = turn_off();
    updates.restart_into = true;
    updates.updates = Some(UpdatesBox {
        checked: true,
        touched: false,
    });
    let boxes = [
        ("turn off", turn_off()),
        ("turn off, updates", updates),
        ("log off", log_off()),
        ("login", login()),
    ];
    let mut got = Vec::new();
    for scheme in ["Reprise Standard", "High Contrast Black", "Dracula"] {
        let theme = Theme {
            colors: crate::schemes::scheme(scheme).unwrap(),
            access_keys: true,
            ..Theme::default()
        };
        for (name, p) in &boxes {
            let fields = Fields::of(p);
            let (text, px) = rend();
            for s in [1, 2] {
                let (w, h) = client(&fields, &text, px, TextUnits::ONE, s);
                let f = form(&fields, &text, px, TextUnits::ONE, s);
                let theme = theme.scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
                draw(&mut c, &text, &theme.paint(), &f, theme.fonts.size_px);
                got.push((format!("{scheme} {name} {s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("powerbox", &got);
}

#[test]
fn the_box_wears_the_schemes_colours() {
    for scheme in ["High Contrast Black", "Dracula"] {
        let theme = Theme {
            colors: crate::schemes::scheme(scheme).unwrap(),
            ..Theme::default()
        };
        let cs = &theme.colors;
        let fields = Fields::of(&turn_off());
        let (text, px) = rend();
        let (w, h) = client(&fields, &text, px, TextUnits::ONE, 1);
        let f = form(&fields, &text, px, TextUnits::ONE, 1);
        let mut c = Canvas::new(w as u32, h as u32);
        draw(&mut c, &text, &theme.paint(), &f, px);
        assert_eq!(c.get(2, h - 2), cs.button_face.argb(), "{scheme}: the face");
        let ok = f.item(OK).unwrap().rect;
        assert_eq!(
            c.get(ok.x, ok.y + 5),
            cs.button_text.argb(),
            "{scheme}: OK's ring"
        );
        let field = f.item(CHOICE).unwrap().rect;
        let mid = (field.x + 20, field.y + field.height / 2);
        let inked = (field.x + 2..field.right() - 20).any(|x| c.get(x, mid.1) == cs.hilight.argb());
        assert!(inked, "{scheme}: the focused list's row is highlighted");
    }
}

/// Writes target/powerbox-preview.png for a visual check: Turn Off with the update check box and
/// Restart Into..., Log Off and the login screen's box.
#[test]
#[ignore = "preview for scripts/pixels-unchanged.sh"]
fn render_powerbox() {
    let (text, px) = rend();
    let theme = Theme {
        access_keys: true,
        ..Theme::default()
    };
    let mut updates = turn_off();
    updates.restart_into = true;
    updates.updates = Some(UpdatesBox {
        checked: false,
        touched: false,
    });
    let boxes: Vec<Fields> = [updates, log_off(), login()]
        .iter()
        .map(Fields::of)
        .collect();
    let sizes: Vec<(i32, i32)> = (boxes.iter())
        .map(|f| client(f, &text, px, TextUnits::ONE, 1))
        .collect();
    let w = sizes.iter().map(|s| s.0 + 10).sum::<i32>() + 10;
    let h = sizes.iter().map(|s| s.1).max().unwrap_or(0) + 20;
    let mut c = Canvas::new(w as u32, h as u32);
    let mut x = 10;
    for (f, (bw, bh)) in boxes.iter().zip(&sizes) {
        let mut b = Canvas::new(*bw as u32, *bh as u32);
        draw(
            &mut b,
            &text,
            &theme.paint(),
            &form(f, &text, px, TextUnits::ONE, 1),
            px,
        );
        c.blit_canvas(x, 10, &b);
        x += bw + 10;
    }
    crate::raster::write_preview(&c, "powerbox-preview.png");
}
