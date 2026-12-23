use super::*;
use crate::interface::Interface;
use crate::logon::{Part, PowerAction, text as strings};

const OUTPUT: Rect = Rect::new(0, 0, 1024, 768);

use crate::pins::fnv;

fn states() -> Vec<(&'static str, Logon)> {
    let empty = Logon::new(Interface::Classic, Vec::new(), false, None);
    let mut filled = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    filled.key(crate::logon::LogonKey::Text("hunter2"));
    let mut message = filled.clone();
    message.fail(strings::session_ended_early());
    let mut busy = filled.clone();
    busy.set_busy(true);
    let mut caps = filled.clone();
    caps.caps_lock = true;
    caps.message = Some(strings::incorrect());
    let mut badge = filled.clone();
    badge.layout = Some("EN".into());
    badge.caps_lock = true;
    let mut badge_focused = badge.clone();
    badge_focused.focus = Part::Layout;
    let mut over_picture = filled.clone();
    over_picture.over_picture = true;
    vec![
        ("empty", empty),
        ("name filled", filled),
        ("message", message),
        ("busy", busy),
        ("caps lock", caps),
        ("layout badge", badge),
        ("layout badge focused", badge_focused),
        ("admin shut down", admin(PowerAction::PowerOff, "")),
        ("admin restart filled", admin(PowerAction::Reboot, "anna")),
        ("admin shut down caps lock and badge", admin_caps()),
        ("shutting down", going_down()),
        ("over a picture", over_picture),
    ]
}

/// The administrator's form for `action` with `name` typed and, after it, a password.
fn admin(action: PowerAction, name: &str) -> Logon {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    m.admin(action);
    if !name.is_empty() {
        m.key(crate::logon::LogonKey::Text(name));
        m.key(crate::logon::LogonKey::Enter);
        m.key(crate::logon::LogonKey::Text("hunter2"));
    }
    m
}

fn going_down() -> Logon {
    let mut m = admin(PowerAction::PowerOff, "anna");
    m.going_down();
    m
}

/// The administrator's form under Caps Lock with the layout badge.
fn admin_caps() -> Logon {
    let mut m = admin(PowerAction::PowerOff, "");
    m.caps_lock = true;
    m.layout = Some("EN".into());
    m
}

fn drawn(m: &Logon, s: i32) -> (Canvas, LogonLayout, Theme) {
    let theme = Theme::default().scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let l = layout(m, &theme, &text, OUTPUT);
    let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
    draw(&mut c, m, &l, &theme, text.for_output(s), s);
    (c, l, theme)
}

#[test]
fn classic_logon_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, m) in states() {
        for s in [1, 2] {
            got.push((format!("{name} @{s}"), fnv(&drawn(&m, s).0)));
        }
    }
    // The test fonts fit the heading in two rows, so the grown dialog is laid out by hand.
    let m = admin_caps();
    for pct in [100, 125] {
        for s in [1, 2] {
            let theme = Theme::default().with_text_size(pct).scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            let l = laid_out(&m, &theme, &text, OUTPUT, 4);
            let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
            draw(&mut c, &m, &l, &theme, text.for_output(s), s);
            let name = format!("admin caps lock and badge in 4 rows {pct}% @{s}");
            got.push((name, fnv(&c)));
        }
    }
    crate::pins::check("classic/logon", &got);
}

#[test]
fn the_classic_dialog_is_centred_and_ok_wears_the_default_ring() {
    let m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    for s in [1, 2] {
        let (c, l, theme) = drawn(&m, s);
        let cs = &theme.colors;
        let d = l.dialog.expect("a dialog");
        assert!(
            (d.x - (OUTPUT.width - d.right())).abs() <= 1,
            "@{s}: centred across, {d:?}"
        );
        assert!(
            (d.y - (OUTPUT.height - d.bottom())).abs() <= 1,
            "@{s}: centred down, {d:?}"
        );
        assert_eq!(
            c.get(0, 0),
            cs.background.argb(),
            "@{s}: the desktop colour"
        );
        assert_eq!(
            c.get(d.x * s, d.y * s),
            cs.button_face.argb(),
            "@{s}: the frame"
        );
        let ok = l.rect(Part::Submit).unwrap().scaled(s);
        let cancel = l.rect(Part::Cancel).unwrap().scaled(s);
        let ring = cs.button_text.argb();
        let mid = ok.y + ok.height / 2;
        assert_eq!(c.get(ok.x, mid), ring, "@{s}: OK's ring on the left");
        assert_eq!(c.get(ok.right() - 1, mid), ring, "@{s}: and the right");
        assert_eq!(
            c.get(ok.x + s, mid),
            cs.button_hilight.argb(),
            "@{s}: bevel inside it"
        );
        assert_eq!(
            c.get(cancel.x, cancel.y + cancel.height / 2),
            cs.button_hilight.argb(),
            "@{s}: Cancel has no ring"
        );
        assert!(cancel.x > ok.right(), "@{s}: OK comes first");
        let power = l.rect(Part::Power).unwrap();
        let name = l.rect(Part::Name).unwrap();
        assert_eq!(
            power.right(),
            name.right(),
            "the buttons line up with the fields"
        );
    }
}

#[test]
fn over_a_picture_only_the_dialog_is_drawn() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    m.over_picture = true;
    for s in [1, 2] {
        let (c, l, theme) = drawn(&m, s);
        let d = l.dialog.expect("a dialog").scaled(s);
        assert_eq!(c.get(0, 0), 0, "@{s}: the picture shows around the dialog");
        assert_eq!(
            c.get(d.x - 1, d.y + d.height / 2),
            0,
            "@{s}: up to its edge"
        );
        assert_eq!(
            c.get(d.x, d.y),
            theme.colors.button_face.argb(),
            "@{s}: the frame"
        );
    }
}

#[test]
fn the_focused_badge_draws_the_focus_rectangle_on_its_edge() {
    crate::pins::fonts();
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    m.layout = Some("EN".into());
    for s in [1, 2] {
        let badge = |m: &Logon| {
            let (c, l, _) = drawn(m, s);
            c.copy_rect(l.rect(Part::Layout).unwrap().scaled(s))
        };
        let rest = badge(&m);
        let mut focused = m.clone();
        focused.focus = Part::Layout;
        let lit = badge(&focused);
        let ink = Theme::default().colors.hilight_text.argb();
        assert_ne!(rest.get(0, 0), ink, "@{s}");
        assert_eq!(lit.get(0, 0), ink, "@{s}: a dot in the corner");
        assert_eq!(lit.get(s, 0), rest.get(s, 0), "@{s}: the dots skip one");
    }
}

#[test]
fn a_focused_button_takes_the_default_ring() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    m.focus = Part::Cancel;
    let (c, l, theme) = drawn(&m, 1);
    let ring = theme.colors.button_text.argb();
    let at = |p: Part| {
        let r = l.rect(p).unwrap();
        c.get(r.x, r.y + r.height / 2)
    };
    assert_eq!(at(Part::Cancel), ring);
    assert_ne!(at(Part::Submit), ring, "OK gives the ring up");
}

#[test]
fn a_greyed_ok_holding_the_focus_while_verifying_draws_no_focus_and_takes_no_enter() {
    let mut focused = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    focused.key(crate::logon::LogonKey::Text("hunter2"));
    focused.key(crate::logon::LogonKey::Tab { back: false });
    assert_eq!(focused.focus, Part::Submit);
    let mut plain = focused.clone();
    plain.focus = Part::Password;
    focused.set_busy(true);
    plain.set_busy(true);
    for s in [1, 2] {
        let ((a, l, _), (b, _, _)) = (drawn(&focused, s), drawn(&plain, s));
        let ok = l.rect(Part::Submit).unwrap().scaled(s);
        let differ = (ok.y..ok.bottom())
            .flat_map(|y| (ok.x..ok.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| a.get(x, y) != b.get(x, y))
            .count();
        assert_eq!(
            differ, 0,
            "@{s}: the greyed OK draws as one without the focus"
        );
    }
    assert_eq!(focused.key(crate::logon::LogonKey::Enter), None);
    assert_eq!(
        focused.focus,
        Part::Submit,
        "the focus stays for when it lights"
    );
}

#[test]
fn the_dialog_grows_with_the_text_and_the_badge_stays_at_the_message_end() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    m.layout = Some("EN".into());
    let text = TextRenderer::load(&Theme::default().fonts);
    let one = layout(&m, &Theme::default(), &text, OUTPUT);
    let big = Theme::default().with_text_size(150);
    let grown = layout(&m, &big, &text, OUTPUT);
    let (a, b) = (one.dialog.unwrap(), grown.dialog.unwrap());
    assert!(b.width > a.width && b.height > a.height, "{a:?} -> {b:?}");
    for l in [&one, &grown] {
        let badge = l.rect(Part::Layout).unwrap();
        let power = l.rect(Part::Power).unwrap();
        assert_eq!(
            badge.right(),
            power.right(),
            "the badge ends where the buttons do"
        );
        assert!(badge.bottom() <= power.y, "above the buttons");
        assert_eq!(badge.width, 16, "the badge keeps the taskbar cell's size");
    }
}

#[test]
fn busy_says_verifying_on_the_first_free_message_line() {
    let mut filled = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    filled.key(crate::logon::LogonKey::Text("hunter2"));
    let mut busy = filled.clone();
    busy.set_busy(true);
    let mut caps = busy.clone();
    caps.caps_lock = true;
    let inked = |m: &Logon| -> Vec<bool> {
        let (c, _, theme) = drawn(m, 1);
        let r = geometry(&theme, OUTPUT, MESSAGE_LINES).message;
        let h = r.height / MESSAGE_LINES as i32;
        let face = theme.colors.button_face.argb();
        (0..MESSAGE_LINES as i32)
            .map(|i| {
                (r.y + i * h..r.y + (i + 1) * h)
                    .any(|y| (r.x..r.right()).any(|x| c.get(x, y) != face))
            })
            .collect()
    };
    assert_eq!(inked(&filled), [false, false], "idle: no text");
    assert_eq!(inked(&busy), [true, false], "busy: the first line");
    assert_eq!(inked(&caps), [true, true], "under the Caps Lock notice");
}

/// Device pixels that differ between `a` and `b`, which are the same size.
fn differing(a: &Canvas, b: &Canvas) -> Vec<(i32, i32)> {
    let (w, h) = (a.width as i32, a.height as i32);
    (0..h)
        .flat_map(|y| (0..w).map(move |x| (x, y)))
        .filter(|&(x, y)| a.get(x, y) != b.get(x, y))
        .collect()
}

#[test]
fn alt_underlines_the_user_name_and_password_labels_and_no_button() {
    crate::pins::fonts();
    for s in [1, 2] {
        let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
        let (plain, l, _) = drawn(&m, s);
        m.key(crate::logon::LogonKey::Alt);
        let (cued, _, _) = drawn(&m, s);
        let changed = differing(&plain, &cued);
        for part in [Part::Name, Part::Password] {
            let f = l.rect(part).unwrap().scaled(s);
            assert!(
                changed.iter().any(|&(_, y)| y >= f.y && y < f.bottom()),
                "{part:?}'s label is underlined at {s}"
            );
        }
        let (name, password) = (l.rect(Part::Name).unwrap(), l.rect(Part::Password).unwrap());
        let rows = Rect::new(0, name.y, name.x, password.bottom() - name.y).scaled(s);
        assert!(
            changed.iter().all(|&(x, y)| rows.contains(x, y)),
            "only the labels change at {s}"
        );
    }
    let mut lock = locked_states().remove(0).1;
    let (plain, _, _) = drawn(&lock, 1);
    lock.key(crate::logon::LogonKey::Alt);
    let (cued, l, _) = drawn(&lock, 1);
    let password = l.rect(Part::Password).unwrap();
    assert!(
        differing(&plain, &cued)
            .iter()
            .all(|&(_, y)| y >= password.y && y < password.bottom()),
        "the lock underlines Password: alone, not its fixed User name: or Switch User"
    );
}

#[test]
fn a_prompt_label_draws_its_ampersand() {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    let asked = "Token & PIN:";
    m.ask(crate::logon::Prompt {
        text: asked.into(),
        echo: false,
    });
    for s in [1, 2] {
        let (c, l, theme) = drawn(&m, s);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px * s as u32 / theme.scale.max(1) as u32;
        let g = geometry(&theme, OUTPUT, MESSAGE_LINES);
        let row = l.rect(Part::Password).unwrap().scaled(s);
        let r = Rect::new(
            g.label_x * s,
            row.y,
            theme.text.len(LABEL_W) * s,
            row.height,
        );
        let mut want = c.clone();
        want.fill_rect(r, theme.colors.button_face);
        let ink = theme.colors.button_text;
        text.for_output(s)
            .draw(&mut want, r, asked, false, ink, Align::Left, px);
        assert!(c == want, "@{s}: the label reads {asked:?}");
    }
}

#[test]
fn a_question_s_label_is_drawn_whole_beside_a_narrower_field() {
    crate::pins::fonts();
    for pct in [100, 150] {
        for s in [1, 2] {
            let theme = Theme::default().with_text_size(pct).scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            let field = |asked: Option<&str>| {
                let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
                if let Some(asked) = asked {
                    m.ask(crate::logon::Prompt {
                        text: asked.into(),
                        echo: false,
                    });
                }
                let l = layout(&m, &theme, &text, OUTPUT);
                let (name, password) = (l.rect(Part::Name), l.rect(Part::Password));
                assert_eq!(name.map(|r| r.x), password.map(|r| r.x), "{asked:?}");
                password.unwrap()
            };
            let plain = field(None);
            assert_eq!(field(Some("PIN:")), plain, "{pct}% @{s}");
            let label_x = geometry(&theme, OUTPUT, MESSAGE_LINES).label_x;
            for asked in [
                "Current password: ",
                "New password: ",
                "Retype new password: ",
            ] {
                let r = field(Some(asked));
                let room = (r.x - label_x) * s;
                let px = theme.fonts.size_px;
                let words = text.for_output(s).measure(asked, false, px);
                assert!(words <= room, "{asked:?} {pct}% @{s}: {words} in {room}");
                assert_eq!(r.right(), plain.right());
            }
            let r = field(Some(&"long ".repeat(40)));
            assert!(r.width >= theme.text.len(100), "{pct}% @{s}: {r:?}");
        }
    }
}

fn locked_states() -> Vec<(&'static str, Logon)> {
    let user = crate::logon::LogonUser {
        name: "anna".into(),
        real_name: "Anna Novak".into(),
        picture: None,
        note: None,
        stock: 0,
    };
    let rest = Logon::locked(Interface::Classic, user.clone(), true, true);
    let mut typed = rest.clone();
    typed.key(crate::logon::LogonKey::Text("hunter2"));
    let mut caps = typed.clone();
    caps.caps_lock = true;
    caps.layout = Some("EN".into());
    let mut failed = typed.clone();
    failed.fail(strings::incorrect());
    let mut busy = typed.clone();
    busy.set_busy(true);
    let mut switch_focused = rest.clone();
    switch_focused.focus = Part::SwitchUser;
    let alone = Logon::locked(Interface::Classic, user.clone(), false, true);
    let powerless = Logon::locked(Interface::Classic, user, true, false);
    let mut remote = rest.clone();
    remote.remote_since = Some(remote_since(false, &[]));
    let mut remote_caps = remote.clone();
    remote_caps.remote_since = Some(remote_since(true, &[]));
    remote_caps.caps_lock = true;
    let mut remote_from = remote_caps.clone();
    remote_from.remote_since = Some(remote_since(true, &crate::logon::tests::LONGEST_CLIENTS));
    vec![
        ("locked", rest),
        ("locked remote", remote),
        ("locked remote on another day with caps lock", remote_caps),
        (
            "locked remote from three computers with caps lock",
            remote_from,
        ),
        ("locked typed", typed),
        ("locked caps lock and badge", caps),
        ("locked failed", failed),
        ("locked busy", busy),
        ("locked switch user focused", switch_focused),
        ("locked without power", powerless),
        ("locked without switch user", alone),
    ]
}

/// `lines` hold the Caps Lock notice when it shows, then the text shown whole: no line is cut.
fn assert_whole(m: &Logon, lines: &[crate::text::Cut], what: &str) {
    let got: Vec<&str> = lines.iter().map(|l| &*l.text).collect();
    let want = crate::logon::tests::whole(m);
    assert_eq!(got.join(" "), want, "{what}: {got:?}");
}

fn remote_since(dated: bool, clients: &[&str]) -> crate::logon::RemoteSince {
    crate::logon::RemoteSince {
        time: "18:27".into(),
        date: dated.then(|| "12/15/2026".into()),
        clients: clients.iter().map(|c| c.to_string()).collect(),
    }
}

#[test]
fn the_remote_lock_notice_fits_whole_under_caps_lock() {
    let mut m = locked_states().remove(0).1;
    for pct in [100, 125] {
        for s in [1, 2] {
            for (dated, caps, clients) in crate::logon::tests::remote_notices() {
                m.remote_since = Some(remote_since(dated, clients));
                m.caps_lock = caps;
                let theme = Theme::default().with_text_size(pct).scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let l = layout(&m, &theme, &text, OUTPUT);
                let rows = laid_rows(&theme, &l);
                let g = geometry(&theme, l.output, rows);
                let px = theme.fonts.size_px * s as u32 / theme.scale.max(1) as u32;
                let width = message_width(&m, &g, s);
                let lines = said_lines(&m, text.for_output(s), width, px, rows);
                assert_whole(
                    &m,
                    &lines,
                    &format!("{pct}% @{s} dated {dated} caps {caps} {clients:?}"),
                );
            }
        }
    }
}

#[test]
fn the_reason_for_a_new_password_fits_whole_beside_its_question() {
    let m = Logon::new(Interface::Classic, Vec::new(), false, Some("jo"));
    for pct in [100, 125, 150] {
        for s in [1, 2] {
            let theme = Theme::default().with_text_size(pct).scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            for (what, m) in crate::logon::tests::asked_for_a_new_password(&m) {
                let what = format!("{pct}% @{s} {what}");
                let l = layout(&m, &theme, &text, OUTPUT);
                let rows = laid_rows(&theme, &l);
                let g = geometry(&theme, l.output, rows);
                let px = theme.fonts.size_px * s as u32 / theme.scale.max(1) as u32;
                let width = message_width(&m, &g, s);
                let lines = said_lines(&m, text.for_output(s), width, px, rows);
                assert_whole(&m, &lines, &what);
                let ok = l.rect(Part::Submit).expect("OK");
                assert!(g.message.bottom() < ok.y, "{what}: above the buttons");
            }
        }
    }
}

#[test]
fn a_full_name_too_long_for_the_lock_is_cut_before_the_user_name() {
    let mut m = locked_states().remove(0).1;
    let text = TextRenderer::load(&Theme::default().fonts);
    let px = Theme::default().fonts.size_px;
    assert_eq!(short_name(&m, &text, 200, px), None, "both names fit");
    assert!(m.rename("Maximiliane Alexandra von Hohenzollern-Sigmaringen"));
    let short = short_name(&m, &text, 200, px).expect("a cut name");
    assert!(short.text().starts_with("Maxi"), "{}", short.text());
    assert!(short.text().ends_with("... (anna)"), "{}", short.text());
    assert!(text.measure(short.text(), false, px) <= 200);
    let login = Logon::new(Interface::Classic, Vec::new(), false, Some("anna"));
    assert_eq!(short_name(&login, &text, 1, px), None, "typed text scrolls");
}

#[test]
fn classic_lock_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, m) in locked_states() {
        for s in [1, 2] {
            got.push((format!("{name} @{s}"), fnv(&drawn(&m, s).0)));
        }
    }
    crate::pins::check("classic/logon-locked", &got);
}

#[test]
fn the_classic_lock_fixes_the_name_and_starts_the_button_row_with_switch_user() {
    let (_, m) = locked_states().remove(0);
    for s in [1, 2] {
        let (c, l, theme) = drawn(&m, s);
        let name = l.rect(Part::Name).unwrap().scaled(s);
        assert_eq!(
            c.get(name.right() - 4 * s, name.y + name.height / 2),
            theme.colors.button_face.argb(),
            "@{s}: the fixed name keeps the face colour"
        );
        let g = geometry(&theme, OUTPUT, MESSAGE_LINES);
        let switch = l.rect(Part::SwitchUser).expect("Switch User");
        assert_eq!(switch.x, g.label_x, "Switch User lines up with the labels");
        assert_eq!(switch.y, g.ok.y, "on the button row");
        assert!(switch.right() < g.ok.x, "left of OK");
    }
    let (_, alone) = locked_states().pop().unwrap();
    let l = drawn(&alone, 1).1;
    assert_eq!(
        l.rect(Part::SwitchUser),
        None,
        "no Switch User unless offered"
    );
    assert!(l.rect(Part::Power).is_some(), "Shut Down... stays");
}

#[test]
fn the_classic_lock_without_power_moves_ok_and_cancel_into_shut_downs_place() {
    let mut states = locked_states().into_iter();
    let (_, m) = states.find(|(n, _)| *n == "locked without power").unwrap();
    assert!(!m.offers_power());
    let (_, l, theme) = drawn(&m, 1);
    let g = geometry(&theme, OUTPUT, MESSAGE_LINES);
    assert_eq!(l.rect(Part::Power), None, "no Shut Down...");
    assert_eq!(l.rect(Part::Cancel), Some(g.power), "Cancel ends the row");
    assert_eq!(l.rect(Part::Submit), Some(g.cancel), "OK left of it");
    assert!(l.rect(Part::SwitchUser).is_some(), "Switch User stays");
}

#[test]
fn the_classic_lock_states_are_distinct() {
    let hashes: Vec<_> = (locked_states().iter())
        .map(|(n, m)| (*n, fnv(&drawn(m, 1).0)))
        .collect();
    for (i, (a, ha)) in hashes.iter().enumerate() {
        for (b, hb) in &hashes[i + 1..] {
            assert_ne!(ha, hb, "{a} and {b} draw the same");
        }
    }
    let login = Logon::new(Interface::Classic, Vec::new(), false, Some("anna"));
    assert_ne!(
        fnv(&drawn(&login, 1).0),
        hashes[0].1,
        "the lock differs from the login dialog"
    );
}

/// Checks the admin form at scale `s`, with and without Caps Lock: the message gets the heading's
/// lines plus the notice's row, and every one of them is inked.
fn assert_admin_heading_whole(theme: &Theme, text: &TextRenderer, s: i32) {
    let mut m = Logon::new(Interface::Classic, Vec::new(), false, None);
    m.admin(PowerAction::PowerOff);
    let mut caps = m.clone();
    caps.caps_lock = true;
    let width = (CLIENT_W - 2 * PAD) * s;
    let t = text.for_output(s);
    let n = crate::text::wrap(t, &strings::admin_shut_down(), width, theme.fonts.size_px).len();
    for m in [&m, &caps] {
        let l = layout(m, theme, text, OUTPUT);
        let rows = n + usize::from(m.caps_lock);
        let flag = m.caps_lock;
        assert_eq!(
            l.dialog,
            Some(
                geometry(theme, OUTPUT, rows.max(MESSAGE_LINES))
                    .chrome
                    .dialog
            ),
            "@{s}, caps {flag}: the message is {rows} rows"
        );
        let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
        draw(&mut c, m, &l, theme, t, s);
        let (password, ok) = (
            l.rect(Part::Password).unwrap(),
            l.rect(Part::Submit).unwrap(),
        );
        let left = (l.dialog.unwrap().x + PAD) * s;
        let face = theme.colors.button_face.argb();
        for row in 0..rows as i32 {
            let top = (password.bottom() + ROW_GAP + row * LINE_H) * s;
            let inked = (top..top + LINE_H * s)
                .flat_map(|y| (left..ok.x * s).map(move |x| (x, y)))
                .any(|(x, y)| c.get(x, y) != face);
            assert!(
                inked,
                "@{s}, caps {flag}: row {} of {rows} is inked",
                row + 1
            );
        }
    }
}

#[test]
fn the_admin_heading_and_the_caps_lock_notice_both_show_whole() {
    crate::pins::fonts();
    for s in [1, 2] {
        let theme = Theme::default().scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        assert_admin_heading_whole(&theme, &text, s);
    }
}

#[test]
fn the_admin_heading_shows_whole_in_a_wider_face_under_caps_lock_too() {
    for s in [1, 2] {
        let mut theme = Theme::default().scaled(s);
        theme.fonts.family = vec!["DejaVu Sans".into()];
        let text = TextRenderer::load(&theme.fonts);
        if !text.has_face("DejaVu Sans") {
            crate::pins::skip!("DejaVu Sans is not installed");
        }
        let width = (CLIENT_W - 2 * PAD) * s;
        let lines = crate::text::wrap(
            text.for_output(s),
            &strings::admin_shut_down(),
            width,
            theme.fonts.size_px,
        );
        if s == 1 {
            assert_eq!(lines.len(), 3, "the heading needs a third line");
        }
        assert_admin_heading_whole(&theme, &text, s);
    }
}

/// The message's lines keep every descender at 100%, 125% and 150% text, at scale 1 and 2.
#[test]
fn the_message_keeps_its_descenders_at_every_text_size_and_scale() {
    crate::pins::fonts();
    let m = admin_caps();
    let mut cut = Vec::new();
    for pct in [100, 125, 150] {
        for s in [1, 2] {
            let theme = Theme::default().with_text_size(pct).scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            let l = laid_out(&m, &theme, &text, OUTPUT, 4);
            let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
            let ((), cuts) =
                crate::pins::clipped_ink(|| draw(&mut c, &m, &l, &theme, text.for_output(s), s));
            cut.extend(
                cuts.into_iter()
                    .filter(|c| c.rows > 0)
                    .map(|c| (pct, s, c.text, c.rows)),
            );
        }
    }
    assert_eq!(cut, Vec::new(), "(text size, scale, line, ink rows cut)");
}

#[test]
fn classic_lock_now_playing_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, m) in crate::logon::media::tests::states(Interface::Classic) {
        for s in [1, 2] {
            let (mut c, l, theme) = drawn(&m, s);
            let text = TextRenderer::load(&theme.fonts);
            crate::interfaces::logon::draw_media(&mut c, &m, &l, &theme, text.for_output(s), s);
            got.push((format!("{name} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("classic/logon-locked-media", &got);
}

#[test]
fn the_user_name_shows_its_start_while_the_password_has_the_focus() {
    let long = "a.very.long.user.name.that.overruns.the.field.".repeat(4);
    let long = long.as_str();
    let form = |name: &str, focus: Part| {
        let mut m = Logon::new(Interface::Classic, Vec::new(), false, Some(name));
        m.focus = focus;
        let (c, l, ..) = drawn(&m, 1);
        c.copy_rect(l.rect(Part::Name).unwrap()).pixels
    };
    let tail = format!("{long}.tail");
    assert!(
        form(long, Part::Password) == form(&tail, Part::Password),
        "the field shows the name's start, whatever follows"
    );
    assert!(
        form(long, Part::Name) != form(&tail, Part::Name),
        "with the focus it shows the caret at the end"
    );
}

/// The login screen with Ease of Access offered, at rest, focused and pressed.
fn ease_states() -> Vec<(&'static str, Logon)> {
    let mut rest = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    rest.ease_of_access = true;
    let mut focused = rest.clone();
    focused.focus = Part::EaseOfAccess;
    let mut pressed = focused.clone();
    pressed.lit = Some((Part::EaseOfAccess, crate::pointer::Interaction::Pressed));
    vec![
        ("ease of access", rest),
        ("ease of access focused", focused),
        ("ease of access pressed", pressed),
    ]
}

#[test]
fn classic_ease_of_access_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, m) in ease_states() {
        for s in [1, 2] {
            got.push((format!("{name} @{s}"), fnv(&drawn(&m, s).0)));
        }
    }
    crate::pins::check("classic/logon-ease", &got);
}

#[test]
fn ease_of_access_is_a_square_button_starting_the_row() {
    let (_, l, _) = drawn(&ease_states().remove(0).1, 1);
    let ease = l.rect(Part::EaseOfAccess).expect("Ease of Access");
    let ok = l.rect(Part::Submit).unwrap();
    assert_eq!(
        (ease.y, ease.height, ease.width),
        (ok.y, ok.height, ok.height)
    );
    let name = l.rect(Part::Name).unwrap();
    assert!(
        ease.right() < ok.x && ease.x < name.x,
        "{ease:?} starts the row"
    );
    let plain = Logon::new(Interface::Classic, Vec::new(), false, Some("alice"));
    assert_eq!(drawn(&plain, 1).1.rect(Part::EaseOfAccess), None);
}

#[test]
fn accented_capitals_keep_their_ink_in_the_prompt_message_and_track() {
    let mut asked = Logon::new(Interface::Classic, Vec::new(), false, Some("Őszi Éva"));
    asked.prompt = Some(crate::logon::Prompt {
        text: "Őszi Ária:".into(),
        echo: true,
    });
    asked.message = Some("Ünnepi Őr".into());
    let user = crate::logon::LogonUser {
        name: "eva".into(),
        real_name: "Éva Ünnepi".into(),
        picture: None,
        note: None,
        stock: 0,
    };
    let mut lock = Logon::locked(Interface::Classic, user, true, true);
    lock.set_media(Some(crate::media::NowPlaying {
        title: "Őszi Ária".into(),
        artist: "Ünnepi Őr".into(),
        ..crate::logon::media::tests::playing()
    }));
    let output = Rect::new(0, 0, 1920, 1440);
    let mut got = Vec::new();
    for (name, m) in [("asked", asked), ("locked", lock)] {
        let looks = [(Interface::Classic, Theme::default())];
        let hashes = crate::pins::keeps_tall_ink(&looks, |theme, s| {
            let theme = theme.scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            let l = layout(&m, &theme, &text, output);
            let mut c = Canvas::new((output.width * s) as u32, (output.height * s) as u32);
            draw(&mut c, &m, &l, &theme, text.for_output(s), s);
            c
        });
        got.extend(hashes.into_iter().map(|(k, h)| (format!("{name} {k}"), h)));
    }
    crate::pins::check("classic/logon_accents", &got);
}
