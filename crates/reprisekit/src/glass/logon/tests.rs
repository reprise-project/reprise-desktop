use super::*;
use crate::art::userpic;
use crate::interface::Interface;
use crate::logon::{LogonKey, LogonUser, Part, PowerAction, UserNote, hit, text as strings};
use crate::pointer::Interaction;
use crate::textedit::Preedit;

const OUTPUT: Rect = Rect::new(0, 0, 1024, 768);

use crate::pins::fnv;

fn users(n: usize) -> Vec<LogonUser> {
    (0..n)
        .map(|i| LogonUser {
            name: format!("user{i}"),
            real_name: if i == 0 {
                "Alice Liddell".into()
            } else {
                String::new()
            },
            picture: (i == 0).then(|| userpic::draw(userpic::ALL[3], 128)),
            note: (i == 1).then_some(UserNote::LoggedOn),
            stock: i,
        })
        .collect()
}

#[test]
fn a_label_follows_the_text_contrast() {
    let text = TextRenderer::load(&crate::interfaces::theme_for(Interface::Glass).fonts);
    crate::text::contrast::assert_follows_contrast("logon label", |level, ink| {
        let r = Rect::new(0, 0, 120, 30);
        let mut c = Canvas::new(120, 30);
        c.fill_rect(r, Color::rgb(0x80, 0x80, 0x80));
        inked(
            &mut c,
            &text.with_contrast(level),
            r,
            10,
            "Welcome",
            false,
            15,
            Ink::haloed(ink),
            1,
        );
        c.pixels
    });
}

fn tile() -> Logon {
    Logon::new(Interface::Glass, users(2), true, Some("user0"))
}

fn states() -> Vec<(&'static str, Logon)> {
    let rest = tile();
    let mut hot = tile();
    hot.key(LogonKey::Text("abc"));
    hot.lit = Some((Part::Submit, Interaction::Hot));
    let mut typed = tile();
    typed.click(Part::SwitchUser);
    typed.click(Part::OtherUser);
    typed.key(LogonKey::Text("carol"));
    let mut tiles = tile();
    tiles.click(Part::SwitchUser);
    let mut message = tile();
    message.key(LogonKey::Text("abc"));
    message.fail(strings::incorrect());
    let mut busy = tile();
    busy.key(LogonKey::Text("abc"));
    busy.set_busy(true);
    let mut tile_hot = tile();
    tile_hot.lit = Some((Part::Tile(0), Interaction::Hot));
    let mut power_hot = tile();
    power_hot.lit = Some((Part::Power, Interaction::Hot));
    vec![
        ("tile", rest),
        ("tile hot", tile_hot),
        ("arrow hot", hot),
        ("typed", typed),
        ("tiles", tiles),
        ("message", message),
        ("busy", busy),
        ("power hot", power_hot),
        ("admin shut down", admin(PowerAction::PowerOff, "")),
        ("admin restart filled", admin(PowerAction::Reboot, "anna")),
        ("shutting down", going_down()),
        ("remote note", remote()),
    ]
}

/// The administrator's form for `action`, with `name` typed and a password.
fn admin(action: PowerAction, name: &str) -> Logon {
    let mut m = tile();
    m.admin(action);
    if !name.is_empty() {
        m.key(LogonKey::Text(name));
        m.key(LogonKey::Enter);
        m.key(LogonKey::Text("hunter2"));
    }
    m
}

fn going_down() -> Logon {
    let mut m = admin(PowerAction::PowerOff, "anna");
    m.going_down();
    m
}

/// The tiles with the first user connected remotely and the second logged on here.
fn remote() -> Logon {
    let mut m = tile();
    m.users[0].note = Some(UserNote::Remote);
    m.click(Part::SwitchUser);
    m
}

/// The tile after a wrong password and the error screen's OK.
fn tile_after_ok() -> Logon {
    let mut m = tile();
    m.key(LogonKey::Text("abc"));
    m.fail(strings::incorrect());
    m.click(Part::MessageOk);
    m
}

fn drawn(m: &Logon, s: i32) -> (Canvas, LogonLayout) {
    drawn_with(m, s, None)
}

fn drawn_with(m: &Logon, s: i32, preedit: Option<Preedit>) -> (Canvas, LogonLayout) {
    drawn_in(m, s, preedit, crate::glass::Mode::Light)
}

fn drawn_in(
    m: &Logon,
    s: i32,
    preedit: Option<Preedit>,
    mode: crate::glass::Mode,
) -> (Canvas, LogonLayout) {
    let g = crate::glass::Settings {
        mode,
        ..Default::default()
    };
    let theme =
        crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g).scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let l = layout(m, &theme, &text, OUTPUT);
    let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
    c.set_preedit(preedit);
    draw(&mut c, m, &l, &theme, text.for_output(s), s);
    (c, l)
}

#[test]
fn glass_logon_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, m) in states()
        .into_iter()
        .chain([("tile after ok", tile_after_ok())])
    {
        for s in [1, 2] {
            got.push((format!("{name} @{s}"), fnv(&drawn(&m, s).0)));
        }
    }
    crate::pins::check("glass/logon", &got);
}

#[test]
fn glass_states_are_distinct() {
    let hashes: Vec<(&str, u64)> = states()
        .into_iter()
        .map(|(name, m)| (name, fnv(&drawn(&m, 1).0)))
        .collect();
    for (i, a) in hashes.iter().enumerate() {
        for b in &hashes[i + 1..] {
            assert_ne!(a.1, b.1, "{} and {} draw alike", a.0, b.0);
        }
    }
}

#[test]
fn glass_tile_after_ok_draws_no_notice() {
    assert_eq!(
        fnv(&drawn(&tile_after_ok(), 1).0),
        fnv(&drawn(&tile(), 1).0),
        "after OK the tile draws as it did before the try"
    );
}

#[test]
fn glass_typed_name_field_draws_a_preedit() {
    let (_, typed) = states().into_iter().find(|(n, _)| *n == "typed").unwrap();
    assert_eq!((typed.screen, typed.focus), (Screen::Typed, Part::Name));
    let (plain, l) = drawn(&typed, 1);
    let (composing, _) = drawn_with(&typed, 1, Preedit::new("hao".into(), 2, 2));
    let field = l.rect(Part::Name).unwrap();
    let inside = |c: &Canvas| -> Vec<u32> {
        (field.y..field.bottom())
            .flat_map(|y| (field.x..field.right()).map(move |x| (x, y)))
            .map(|(x, y)| c.get(x, y))
            .collect()
    };
    assert_ne!(
        inside(&plain),
        inside(&composing),
        "the name field shows the preedit"
    );
}

#[test]
fn logon_column_is_glass_fit_for_glass_and_the_default_for_classic() {
    use crate::interfaces::logon::logon_column;
    let theme = crate::interfaces::theme_for(Interface::Glass);
    assert_eq!(
        logon_column(&tile(), &theme, OUTPUT),
        column(&theme, OUTPUT)
    );
    let m = Logon::new(Interface::Classic, users(2), true, None);
    assert_eq!(logon_column(&m, &theme, OUTPUT), crate::logon::COLUMN);
}

#[test]
fn glass_frames_have_partial_alpha_on_curves_at_2() {
    let (c, l) = drawn(&tile(), 2);
    assert_eq!(
        c.get(0, 0),
        0,
        "the wallpaper is the host's: the corner stays clear"
    );
    for part in [Part::Tile(0), Part::Submit, Part::SwitchUser, Part::Power] {
        let r = l
            .rect(part)
            .unwrap_or_else(|| panic!("{part:?} is laid out"))
            .scaled(2);
        let corner: Vec<u32> = (0..12)
            .flat_map(|y| (0..12).map(move |x| (x, y)))
            .map(|(x, y)| c.get(r.x + x, r.y + y) >> 24)
            .collect();
        assert!(
            corner.iter().any(|a| (1..255).contains(a)),
            "{part:?}'s corner curve is anti-aliased at 2: {corner:?}"
        );
        assert_eq!(corner[0], 0, "{part:?}'s outermost corner pixel is clear");
    }
}

#[test]
fn glass_hit_finds_arrow_switch_user_and_power() {
    let m = tile();
    let (_, l) = drawn(&m, 1);
    let centre = |p: Part| {
        let r = l.rect(p).unwrap_or_else(|| panic!("{p:?} is laid out"));
        (r.x + r.width / 2, r.y + r.height / 2)
    };
    for part in [
        Part::Password,
        Part::Submit,
        Part::SwitchUser,
        Part::Power,
        Part::PowerMenu,
    ] {
        let (x, y) = centre(part);
        assert_eq!(hit(&l, x, y), Some(part), "{part:?} at its centre");
    }
    assert_eq!(hit(&l, 2, 2), None, "the wallpaper is nothing");
    let (field, arrow) = (
        l.rect(Part::Password).unwrap(),
        l.rect(Part::Submit).unwrap(),
    );
    assert!(
        arrow.x >= field.right(),
        "the arrow sits right of the field"
    );
    assert!(
        (centre(Part::Submit).1 - centre(Part::Password).1).abs() <= 1,
        "and on its line"
    );
    let switch = l.rect(Part::SwitchUser).unwrap();
    assert!(
        switch.y > field.bottom(),
        "Switch User comes under the field"
    );
    assert!(
        (centre(Part::SwitchUser).0 - OUTPUT.width / 2).abs() <= 1,
        "centred across"
    );
    let (power, menu) = (
        l.rect(Part::Power).unwrap(),
        l.rect(Part::PowerMenu).unwrap(),
    );
    assert_eq!(
        menu.x,
        power.right(),
        "the options arrow joins the power button"
    );
    assert!(
        menu.right() < OUTPUT.right() && power.bottom() < OUTPUT.bottom(),
        "both inside the screen, bottom right"
    );
    assert!(power.x > OUTPUT.width * 3 / 4 && power.y > OUTPUT.height * 3 / 4);

    let mut tiles = tile();
    tiles.click(Part::SwitchUser);
    let (_, l) = drawn(&tiles, 1);
    let (a, b, other) = (
        l.rect(Part::Tile(0)).unwrap(),
        l.rect(Part::Tile(1)).unwrap(),
        l.rect(Part::OtherUser).unwrap(),
    );
    assert!(
        a.right() <= b.x && b.right() <= other.x,
        "one row, in order"
    );
    assert_eq!((a.y, a.y), (b.y, other.y), "on one line");
    assert_eq!(
        hit(&l, b.x + b.width / 2, b.y + b.height / 2),
        Some(Part::Tile(1))
    );
    assert_eq!(l.rect(Part::Password), None, "no field on the tiles");
}

fn locked_states() -> Vec<(&'static str, Logon)> {
    let user = users(1).remove(0);
    let rest = Logon::locked(Interface::Glass, user.clone(), true, true);
    let mut typed = rest.clone();
    typed.key(LogonKey::Text("hunter2"));
    typed.caps_lock = true;
    typed.layout = Some("EN".into());
    let mut failed = rest.clone();
    failed.key(LogonKey::Text("x"));
    failed.fail(strings::incorrect());
    let mut busy = rest.clone();
    busy.key(LogonKey::Text("hunter2"));
    busy.set_busy(true);
    let mut arrow = rest.clone();
    arrow.focus = Part::Submit;
    let alone = Logon::locked(Interface::Glass, user.clone(), false, true);
    let powerless = Logon::locked(Interface::Glass, user, true, false);
    let mut remote = rest.clone();
    remote.remote_since = Some(remote_since(false, &[]));
    let mut remote_caps = remote.clone();
    remote_caps.remote_since = Some(remote_since(true, &[]));
    remote_caps.caps_lock = true;
    let mut remote_from = remote_caps.clone();
    remote_from.remote_since = Some(remote_since(true, &crate::logon::tests::LONGEST_CLIENTS));
    vec![
        ("locked", rest),
        ("locked arrow focused", arrow),
        ("locked remote", remote),
        ("locked remote on another day with caps lock", remote_caps),
        (
            "locked remote from three computers with caps lock",
            remote_from,
        ),
        ("locked typed with caps lock and badge", typed),
        ("locked failed", failed),
        ("locked busy", busy),
        ("locked without power", powerless),
        ("locked without switch user", alone),
    ]
}

/// The focused arrow wears a dotted rectangle `FOCUS_PAD` px round it, and nothing else
/// changes but the arrow's rim and the field it took the focus from.
#[test]
fn the_focused_arrow_wears_a_dotted_rectangle() {
    let rest = Logon::locked(Interface::Glass, users(1).remove(0), true, true);
    let mut focused = rest.clone();
    focused.focus = Part::Submit;
    for s in [1, 2] {
        let (before, l) = drawn(&rest, s);
        let (after, _) = drawn(&focused, s);
        let arrow = l.rect(Part::Submit).expect("the arrow");
        let ring = arrow.inset(-FOCUS_PAD).scaled(s);
        let field = l.rect(Part::Password).expect("the field").scaled(s);
        for y in 0..after.height as i32 {
            for x in 0..after.width as i32 {
                if after.get(x, y) != before.get(x, y) {
                    assert!(
                        ring.contains(x, y) || field.contains(x, y),
                        "@{s}: only the arrow, its ring and the field's caret change, not {x},{y}"
                    );
                }
            }
        }
        let dots = (ring.x..ring.right())
            .filter(|&x| after.get(x, ring.y) != before.get(x, ring.y))
            .count() as i32;
        assert!(
            dots * 3 > ring.width && dots * 3 < 2 * ring.width,
            "@{s}: a dotted top edge, {dots} of {} px",
            ring.width
        );
    }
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
                let theme = crate::interfaces::theme_for(Interface::Glass)
                    .with_text_size(pct)
                    .scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let l = layout(&m, &theme, &text, OUTPUT);
                let laid = laid(&theme, &l);
                let g = geometry(&m, &theme, l.output, laid);
                let notice = g.notice.expect("the lock's notice row");
                let below = l.rect(Part::SwitchUser).expect("Switch User");
                let px = ui_px(&theme) * s as u32;
                let width = notice.width * s;
                let lines = notice_lines(&m, text.for_output(s), width, px, laid.rows);
                let what = format!("{pct}% @{s} dated {dated} caps {caps} {clients:?}");
                assert_whole(&m, &lines, &what);
                let last = notice.y + lines.len() as i32 * notice.height;
                assert!(last <= below.y, "{what}: the notice ends above Switch User");
            }
        }
    }
}

#[test]
fn the_reason_for_a_new_password_fits_whole_beside_its_question() {
    let listed = Logon::new(Interface::Glass, users(3), true, None);
    let typed = Logon::new(Interface::Glass, Vec::new(), false, Some("jo"));
    for pct in [100, 125, 150] {
        for s in [1, 2] {
            let theme = crate::interfaces::theme_for(Interface::Glass)
                .with_text_size(pct)
                .scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            let asked = [&listed, &typed]
                .into_iter()
                .flat_map(crate::logon::tests::asked_for_a_new_password);
            for (what, m) in asked {
                let what = format!("{pct}% @{s} {:?} {what}", m.screen);
                let l = layout(&m, &theme, &text, OUTPUT);
                let laid = laid(&theme, &l);
                let g = geometry(&m, &theme, l.output, laid);
                let notice = g.notice.expect("the notice row");
                let px = ui_px(&theme) * s as u32;
                let width = notice.width * s;
                let lines = notice_lines(&m, text.for_output(s), width, px, laid.rows);
                assert_whole(&m, &lines, &what);
                let last = notice.y + lines.len() as i32 * notice.height;
                let below = l.rect(Part::SwitchUser).map_or(g.mark.y, |r| r.y);
                assert!(last <= below, "{what}: the notice ends above {below}");
            }
        }
    }
}

#[test]
fn glass_lock_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, m) in locked_states() {
        for s in [1, 2] {
            got.push((format!("{name} @{s}"), fnv(&drawn(&m, s).0)));
        }
    }
    crate::pins::check("glass/logon-locked", &got);
}

/// The lock's field with its cue, with the cue and the caret blinked off, and with a password.
fn lock_fields() -> Vec<(&'static str, Logon)> {
    let user = users(1).remove(0);
    let empty = Logon::locked(Interface::Glass, user, true, true);
    let mut away = empty.clone();
    away.focus = Part::Power;
    let mut typed = empty.clone();
    typed.key(LogonKey::Text("hunter2"));
    vec![("cue", empty), ("cue unfocused", away), ("typed", typed)]
}

/// Device px of the lock's password field at `s`, and its inner left edge.
fn lock_field(l: &LogonLayout, s: i32) -> (Rect, i32) {
    let f = l.rect(Part::Password).unwrap().scaled(s);
    (f, f.x + FIELD_PAD * s)
}

#[test]
fn glass_lock_field_pins_in_both_modes_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
        for (name, m) in lock_fields() {
            for s in [1, 2] {
                let (c, l) = drawn_in(&m, s, None, mode);
                let (f, _) = lock_field(&l, s);
                let mut field = Canvas::new(f.width as u32, f.height as u32);
                for y in 0..f.height {
                    for x in 0..f.width {
                        field.pixels[(y * f.width + x) as usize] = c.get(f.x + x, f.y + y);
                    }
                }
                got.push((format!("{mode:?} {name} @{s}"), fnv(&field)));
            }
        }
    }
    crate::pins::check("glass/logon-field", &got);
}

#[test]
fn the_lock_field_inks_its_password_dark_in_both_modes() {
    let (_, typed) = lock_fields().pop().unwrap();
    for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
        let (c, l) = drawn_in(&typed, 1, None, mode);
        let (f, x) = lock_field(&l, 1);
        let darkest = (x..f.right() - FIELD_PAD)
            .flat_map(|x| (f.y + 2..f.bottom() - 2).map(move |y| (x, y)))
            .map(|(x, y)| (c.get(x, y) >> 8) as u8)
            .min()
            .unwrap();
        assert!(
            darkest < 0x20,
            "{mode:?}: the dots ink in black, darkest {darkest:#x}"
        );
    }
}

/// The lock field's cue starts with a P on the pen's column; the caret stands in the columns
/// before the P's ink, inverting the white there and leaving the P as it is.
#[test]
fn the_lock_fields_caret_stands_before_the_cue_it_starts_on() {
    let fields = lock_fields();
    let (on, off) = (&fields[0].1, &fields[1].1);
    for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
        for s in [1, 2] {
            let (a, l) = drawn_in(on, s, None, mode);
            let (b, _) = drawn_in(off, s, None, mode);
            let (f, x) = lock_field(&l, s);
            let rows = f.y + 2 * s..f.bottom() - 2 * s;
            let first_ink = (x - s..f.right())
                .find(|&cx| rows.clone().any(|y| b.get(cx, y) != 0xFFFF_FFFF))
                .unwrap();
            if s == 1 {
                assert!(
                    (x..=x + 1).contains(&first_ink),
                    "{mode:?}: the cue's P stands on the pen, past its side bearing: {first_ink} at pen {x}"
                );
            }
            let mut inverted = 0;
            for y in rows.clone() {
                for cx in x - s..f.right() - FIELD_PAD * s {
                    let (got, under) = (a.get(cx, y), b.get(cx, y));
                    if (first_ink - s..first_ink).contains(&cx) && got != under {
                        assert_eq!(
                            got,
                            0xFF00_0000 | !under & 0x00FF_FFFF,
                            "{mode:?} @{s}: ({cx}, {y}) under the caret inverted"
                        );
                        inverted += 1;
                    } else {
                        assert_eq!(got, under, "{mode:?} @{s}: ({cx}, {y}) off the caret");
                    }
                }
            }
            assert!(
                inverted >= 12 * s * s,
                "{mode:?} @{s}: the caret covers the line, {inverted} px"
            );
        }
    }
}

#[test]
fn the_glass_lock_shows_switch_user_only_when_offered_and_keeps_power() {
    let states = locked_states();
    let (c, with) = drawn(&states[0].1, 1);
    let (_, without) = drawn(&states.last().unwrap().1, 1);
    assert!(with.rect(Part::SwitchUser).is_some());
    assert_eq!(without.rect(Part::SwitchUser), None);
    for l in [&with, &without] {
        assert!(l.rect(Part::Power).is_some() && l.rect(Part::PowerMenu).is_some());
        assert_eq!(
            l.rect(Part::Tile(0)),
            with.rect(Part::Tile(0)),
            "the tile stays put"
        );
    }
    let mut login = tile();
    login.users.truncate(1);
    let (lc, _) = drawn(&login, 1);
    assert!(
        c != lc,
        "the Locked line sets the lock apart from the login tile"
    );
    let hashes: Vec<u64> = states.iter().map(|(_, m)| fnv(&drawn(m, 1).0)).collect();
    for (i, a) in hashes.iter().enumerate() {
        assert!(!hashes[i + 1..].contains(a), "{} repeats", states[i].0);
    }
}

fn busy() -> Logon {
    let mut m = tile();
    m.key(LogonKey::Text("abc"));
    m.set_busy(true);
    m
}

/// The busy screen at `step` and its ring's device rect.
fn spun(step: u32, s: i32) -> (Canvas, Rect) {
    let mut m = busy();
    m.spin = step;
    let theme = crate::interfaces::theme_for(Interface::Glass).scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let (c, l) = drawn(&m, s);
    let ring = spinner_rect(&m, &l, &theme, text.for_output(s), s).expect("busy shows the ring");
    (c, ring)
}

#[test]
fn glass_spinner_steps_pin_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for step in [0, 15, 30, 45] {
        for s in [1, 2] {
            got.push((format!("step {step} @{s}"), fnv(&spun(step, s).0)));
        }
    }
    crate::pins::check("glass/logon-spin", &got);
}

#[test]
fn a_quarter_of_the_steps_turns_the_ring_a_quarter_clockwise() {
    for s in [1, 2] {
        let (still, r) = spun(0, s);
        let (turned, _) = spun(SPIN_STEPS / 4, s);
        let n = r.width;
        for y in 0..n {
            for x in 0..n {
                let want = still.get(r.x + y, r.y + n - 1 - x);
                let got = turned.get(r.x + x, r.y + y);
                let off =
                    (0..4).map(|k| ((want >> (8 * k)) & 0xFF).abs_diff((got >> (8 * k)) & 0xFF));
                assert!(
                    off.max().unwrap() <= 1,
                    "@{s} ({x}, {y}): {got:08x}, turned from {want:08x}"
                );
            }
        }
        assert_ne!(fnv(&still), fnv(&turned), "@{s}: the ring moved");
    }
}

#[test]
fn the_ring_alone_redraws_to_the_whole_screens_pixels() {
    let theme = crate::interfaces::theme_for(Interface::Glass).scaled(2);
    let text = TextRenderer::load(&theme.fonts);
    let (mut c, l) = drawn(&busy(), 2);
    let mut m = busy();
    m.spin = 7;
    draw_spinner(&mut c, &m, &l, &theme, text.for_output(2), 2);
    assert!(
        c.pixels == drawn(&m, 2).0.pixels,
        "step 7 drawn alone equals step 7 drawn whole"
    );
    let r = spinner_rect(&m, &l, &theme, text.for_output(2), 2).unwrap();
    let alpha: Vec<u32> = (r.y..r.bottom())
        .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
        .map(|(x, y)| c.get(x, y) >> 24)
        .collect();
    assert!(
        alpha.iter().any(|a| (1..255).contains(a)),
        "the ring's edge is anti-aliased at 2"
    );
    assert_eq!(alpha[0], 0, "the ring's corner is clear");
}

#[test]
fn the_ring_steps_with_time_and_comes_round() {
    use std::time::Duration;
    let step = |ms| spin_step(Duration::from_millis(ms));
    assert_eq!(step(0), 0);
    assert_eq!(step(u64::from(SPIN_STEP_MS) - 1), 0);
    assert_eq!(step(u64::from(SPIN_STEP_MS)), 1);
    assert_eq!(
        step(u64::from(SPIN_STEP_MS * SPIN_STEPS)),
        0,
        "a whole turn"
    );
    let theme = crate::interfaces::theme_for(Interface::Glass);
    let text = TextRenderer::load(&theme.fonts);
    let (_, l) = drawn(&tile(), 1);
    let ring = spinner_rect(&tile(), &l, &theme, &text, 1);
    assert_eq!(ring, None, "no ring while not busy");
}

fn shown(m: &Logon, s: i32, show: Show) -> (Canvas, LogonLayout) {
    let theme = crate::interfaces::theme_for(Interface::Glass).scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let l = layout(m, &theme, &text, OUTPUT);
    let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
    draw_shown(&mut c, m, &l, &theme, text.for_output(s), s, show);
    (c, l)
}

#[test]
fn a_frame_drawn_over_all_but_it_gives_the_whole_screen() {
    let mut tile_hot = tile();
    tile_hot.lit = Some((Part::Tile(0), Interaction::Hot));
    let mut tiles = tile();
    tiles.click(Part::SwitchUser);
    let mut typed = tiles.clone();
    typed.click(Part::OtherUser);
    let cases = [
        ("tile", tile(), Part::Tile(0)),
        ("tile hot", tile_hot, Part::Tile(0)),
        ("tiles, focused", tiles.clone(), Part::Tile(0)),
        ("tiles, other", tiles, Part::Tile(1)),
        ("typed", typed, Part::OtherUser),
    ];
    for (name, m, part) in cases {
        for s in [1, 2] {
            let theme = crate::interfaces::theme_for(Interface::Glass).scaled(s);
            let (mut c, l) = shown(&m, s, Show::AllBut(part));
            let whole = drawn(&m, s).0;
            assert!(
                c.pixels != whole.pixels,
                "{name} @{s}: the frame is left out"
            );
            draw_frame(&mut c, &m, &l, &theme, s, part);
            assert!(
                c.pixels == whole.pixels,
                "{name} @{s}: the frame completes the screen"
            );
        }
    }
}

#[test]
fn the_chrome_is_the_same_on_every_screen_and_holds_no_block() {
    let mut tiles = tile();
    tiles.click(Part::SwitchUser);
    let mut message = tile();
    message.fail(strings::incorrect());
    let (chrome, l) = shown(&tile(), 1, Show::Chrome);
    for (name, m) in [("tiles", tiles), ("message", message), ("busy", busy())] {
        assert!(
            shown(&m, 1, Show::Chrome).0.pixels == chrome.pixels,
            "{name}: the chrome draws as on the tile"
        );
    }
    let frame = l.rect(Part::Tile(0)).unwrap();
    let field = l.rect(Part::Password).unwrap();
    for r in [frame, field] {
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                assert_eq!(chrome.get(x, y), 0, "({x}, {y}) is clear without the block");
            }
        }
    }
    let power = l.rect(Part::Power).unwrap();
    assert_ne!(
        chrome.get(power.x + 4, power.y + 4),
        0,
        "the power button is chrome"
    );
}

/// `part`'s picture frame at `pose` laid in turn: its glow, the whole glass box, then every picture
/// pixel over them.
fn draw_posed_layered(c: &mut Canvas, m: &Logon, part: Part, pose: &Pose, s: i32) {
    if !c.reaches(pose.reach(s)) {
        return;
    }
    let picture = user_of(m, part).and_then(|u| u.picture.as_ref());
    let r = pose.rect;
    if pose.look.glow > 0.0 {
        glow(c, r, pose.radius, pose.look.glow, s);
    }
    glass_box_look(c, r, pose.radius, &pose.look, s);
    let inner = r.inset(pose.pad.round() as i32);
    let (w, h) = (inner.width, inner.height);
    if w <= 0 || h <= 0 {
        return;
    }
    let k = f64::from(s);
    let pic = picture.map(|p| p.resample_box(w as u32, h as u32));
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (f64::from(x), f64::from(y));
            let cov = rounded(fx, fy, f64::from(w), f64::from(h), PICTURE_R * k);
            if cov <= 0.0 {
                continue;
            }
            let p = match &pic {
                Some(p) => shape::unpack(p.get(x, y)),
                None => person(
                    (centre(x, s) + 0.5) / f64::from(w / s),
                    (centre(y, s) + 0.5) / f64::from(h / s),
                ),
            };
            put_over(c, inner.x + x, inner.y + y, shape::scale(p, cov));
        }
    }
}

#[test]
fn a_flying_frame_draws_as_its_glow_box_and_picture_laid_in_turn() {
    let mut tiles = tile();
    tiles.click(Part::SwitchUser);
    let mut see_through = tiles.clone();
    let mut pic = userpic::draw(userpic::ALL[1], 128);
    for p in pic.pixels.iter_mut().step_by(5) {
        *p = shape::pack(shape::scale(shape::unpack(*p), 0.5));
    }
    see_through.users[0].picture = Some(pic);
    let cases = [
        ("picture", tiles.clone(), Part::Tile(0)),
        ("person", tiles, Part::OtherUser),
        ("see-through picture", see_through, Part::Tile(0)),
    ];
    for (name, from_m, part) in cases {
        let mut to_m = from_m.clone();
        to_m.click(part);
        for s in [1, 2] {
            let theme = crate::interfaces::theme_for(Interface::Glass).scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            let pose_on = |m: &Logon| {
                let l = layout(m, &theme, &text, OUTPUT);
                pose(m, &l, &theme, s, part).expect("the frame is on the screen")
            };
            let (from, to) = (pose_on(&from_m), pose_on(&to_m));
            assert!(
                part != Part::Tile(0) || from.look.glow > 0.0,
                "{name}: the focused tile flies out of its glow"
            );
            let under = drawn(&to_m, s).0;
            for i in 0..=PICK_MS / 16 {
                let u = crate::anim::Ease::OutCubic.apply(i as f32 * 16.0 / PICK_MS as f32);
                let at = Pose::between(&from, &to, f64::from(u.min(1.0)));
                let r = at.rect;
                let off = Pose {
                    rect: Rect::new(-r.width / 2, r.y, r.width, r.height),
                    ..at
                };
                let half = Rect::new(0, 0, r.x + r.width / 2, under.height as i32);
                for (how, pose, clip) in [
                    ("whole", at, None),
                    ("clipped", at, Some(half)),
                    ("past the edge", off, None),
                ] {
                    let draw_in = |f: fn(&mut Canvas, &Logon, Part, &Pose, i32)| {
                        let mut c = under.clone();
                        match clip {
                            Some(r) => c.with_clip(r, |c| f(c, &to_m, part, &pose, s)),
                            None => f(&mut c, &to_m, part, &pose, s),
                        }
                        c
                    };
                    assert!(
                        draw_in(draw_posed).pixels == draw_in(draw_posed_layered).pixels,
                        "{name} @{s}, frame {i}, {how}: the same pixels as laid in turn"
                    );
                }
            }
        }
    }
}

#[test]
fn glass_lock_now_playing_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, m) in crate::logon::media::tests::states(Interface::Glass) {
        for s in [1, 2] {
            let (mut c, l) = drawn(&m, s);
            let g = crate::glass::Settings {
                mode: crate::glass::Mode::Light,
                ..Default::default()
            };
            let theme =
                crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g)
                    .scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            crate::interfaces::logon::draw_media(&mut c, &m, &l, &theme, text.for_output(s), s);
            got.push((format!("{name} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("glass/logon-locked-media", &got);
}

/// `m` as a host shows it under High Contrast `k`: the desktop colour, then the screen and its push
/// buttons over it.
fn drawn_contrast(
    m: &Logon,
    k: crate::glass::contrast::Contrast,
    s: i32,
) -> (Canvas, LogonLayout, Theme) {
    let g = crate::glass::Settings {
        contrast: Some(k),
        ..Default::default()
    };
    let theme =
        crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g).scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let l = layout(m, &theme, &text, OUTPUT);
    let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
    c.fill_rect(c.bounds(), theme.colors.background);
    crate::interfaces::logon::draw_logon(&mut c, m, &l, &theme, text.for_output(s), s);
    (c, l, theme)
}

/// Every login and lock state under High Contrast.
fn contrast_states() -> Vec<(&'static str, Logon)> {
    let mut focused_tile = tile();
    focused_tile.click(Part::SwitchUser);
    let mut switch_hot = tile();
    switch_hot.lit = Some((Part::SwitchUser, Interaction::Hot));
    let mut menu_hot = tile();
    menu_hot.lit = Some((Part::PowerMenu, Interaction::Hot));
    (states().into_iter())
        .chain(locked_states())
        .chain([
            ("tile after ok", tile_after_ok()),
            ("tiles focused", focused_tile),
            ("switch user hot", switch_hot),
            ("power menu hot", menu_hot),
        ])
        .collect()
}

/// Whether `argb` is a mix of three of `cs`'s colours, as where a rounded outline meets its fill
/// and the ground.
fn mixes_three(cs: &ColorScheme, argb: u32) -> bool {
    let mut inks: Vec<[f64; 3]> = (cs.pairs().into_iter())
        .map(|(_, c)| [c.r, c.g, c.b].map(f64::from))
        .collect();
    inks.sort_by(|a, b| a.partial_cmp(b).unwrap());
    inks.dedup();
    let p = [16, 8, 0].map(|k| f64::from((argb >> k) & 0xFF));
    let sub = |a: [f64; 3], b: [f64; 3]| std::array::from_fn::<f64, 3, _>(|i| a[i] - b[i]);
    let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
    let n = inks.len();
    (0..n).any(|i| {
        (i + 1..n).any(|j| {
            (j + 1..n).any(|k| {
                let (u, v, w) = (
                    sub(inks[i], inks[k]),
                    sub(inks[j], inks[k]),
                    sub(p, inks[k]),
                );
                let (uu, uv, vv) = (dot(u, u), dot(u, v), dot(v, v));
                let det = uu * vv - uv * uv;
                if det.abs() < 1e-6 {
                    return false;
                }
                let s = (vv * dot(u, w) - uv * dot(v, w)) / det;
                let t = (uu * dot(v, w) - uv * dot(u, w)) / det;
                let off = sub(w, std::array::from_fn(|q| s * u[q] + t * v[q]));
                let e = 0.02;
                s >= -e && t >= -e && s + t <= 1.0 + e && dot(off, off).sqrt() < 3.0
            })
        })
    })
}

#[test]
fn under_high_contrast_the_lock_and_login_draw_in_the_scheme() {
    use crate::glass::contrast::Contrast;
    for k in [Contrast::Black, Contrast::White] {
        let cs = k.colors();
        for (state, m) in contrast_states() {
            let (c, l, theme) = drawn_contrast(&m, k, 1);
            let g = geometry(&m, &theme, l.output, laid(&theme, &l));
            let pictures: Vec<Rect> = (frames(&g).iter())
                .map(|f| f.rect.inset(f.pad))
                .chain(g.message)
                .collect();
            for y in 0..c.height as i32 {
                for x in 0..c.width as i32 {
                    if pictures.iter().any(|r| r.contains(x, y)) {
                        continue;
                    }
                    let px = c.get(x, y);
                    assert!(
                        crate::schemes::in_scheme(&cs, px) || mixes_three(&cs, px),
                        "{k:?} {state}: ({x}, {y}) {px:08X} is a scheme colour"
                    );
                }
            }
        }
    }
}

#[test]
fn under_high_contrast_a_lit_frame_and_power_half_take_the_highlight() {
    use crate::glass::contrast::Contrast;
    let cs = Contrast::Black.colors();
    let mut tile_hot = tile();
    tile_hot.lit = Some((Part::Tile(0), Interaction::Hot));
    let mut power_hot = tile();
    power_hot.lit = Some((Part::Power, Interaction::Hot));
    let (c, l, _) = drawn_contrast(&tile_hot, Contrast::Black, 1);
    let frame = l.rect(Part::Tile(0)).expect("the tile's frame");
    assert_eq!(
        c.get(frame.x + 3, frame.y + frame.height / 2),
        cs.hilight.argb(),
        "a hot frame is the highlight"
    );
    let (c, l, _) = drawn_contrast(&power_hot, Contrast::Black, 1);
    let power = l.rect(Part::Power).expect("the power button");
    assert_eq!(
        c.get(power.x + 3, power.y + power.height / 2),
        cs.hilight.argb(),
        "a hot power half is the highlight"
    );
}

#[test]
fn under_high_contrast_switch_user_and_ok_are_push_buttons_on_the_desktop_colour() {
    use crate::glass::contrast::Contrast;
    for k in [Contrast::Black, Contrast::White] {
        let cs = k.colors();
        let mut error = tile();
        error.key(LogonKey::Text("abc"));
        error.fail(strings::incorrect());
        for (m, part) in [(tile(), Part::SwitchUser), (error, Part::MessageOk)] {
            let (c, l, _) = drawn_contrast(&m, k, 1);
            let r = l.rect(part).expect("the button");
            let r = Rect::new(r.x - l.output.x, r.y - l.output.y, r.width, r.height);
            let (cx, cy) = (r.x + r.width / 2, r.y + r.height / 2);
            assert_eq!(
                c.get(r.x + 6, cy),
                cs.button_face.argb(),
                "{k:?} {part:?}: inside the bevel and the focus ring is the button face"
            );
            for (x, y) in [
                (r.x - 1, cy),
                (r.right(), cy),
                (cx, r.y - 1),
                (cx, r.bottom()),
            ] {
                assert_eq!(
                    c.get(x, y),
                    cs.background.argb(),
                    "{k:?} {part:?}: ({x}, {y}) round the button is the desktop colour"
                );
            }
        }
    }
}

#[test]
fn the_note_under_a_name_reads_on_a_pale_wallpaper() {
    crate::pins::fonts();
    let theme = crate::interfaces::theme_for(Interface::Glass);
    let text = TextRenderer::load(&theme.fonts);
    let sand = Color::rgb(0xE6, 0xD5, 0xB8);
    let r = Rect::new(0, 0, 120, 16);
    let mut c = Canvas::new(120, 16);
    c.fill_rect(r, sand);
    let words = UserNote::Locked.text();
    label(
        &mut c,
        &text,
        r,
        &words,
        ui_px(&theme),
        Ink::haloed(NOTE_INK),
        1,
    );
    let darkest = (0..r.height)
        .flat_map(|y| (0..r.width).map(move |x| (x, y)))
        .map(|(x, y)| (c.get(x, y) >> 8) & 0xFF)
        .min()
        .unwrap();
    assert!(
        darkest * 3 < u32::from(sand.g),
        "the halo darkens the wallpaper beside the note to under a third, got {darkest}"
    );
}

#[test]
fn under_high_contrast_white_the_name_is_flat_text_without_a_halo() {
    use crate::glass::contrast::Contrast;
    let k = Contrast::White;
    let cs = k.colors();
    let m = tile();
    let (c, l, theme) = drawn_contrast(&m, k, 1);
    let g = geometry(&m, &theme, l.output, laid(&theme, &l));
    let r = g.name.expect("the tile's name row");
    let r = Rect::new(r.x - l.output.x, r.y - l.output.y, r.width, r.height);
    let text = TextRenderer::load(&theme.fonts);
    let mut flat = Canvas::new(c.width, c.height);
    flat.fill_rect(r, cs.background);
    let px = theme.text.px(NAME_PX);
    label(
        &mut flat,
        &text,
        r,
        m.users[0].shown(),
        px,
        Ink::flat(cs.window_text),
        1,
    );
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            assert_eq!(
                c.get(x, y),
                flat.get(x, y),
                "({x}, {y}) is the window text on the desktop colour"
            );
        }
    }
}

#[test]
fn glass_contrast_logon_pins_at_scale_1_and_2() {
    use crate::glass::contrast::Contrast;
    crate::pins::fonts();
    let mut got = Vec::new();
    for (k, name) in [(Contrast::Black, "black"), (Contrast::White, "white")] {
        for (state, m) in contrast_states() {
            for s in [1, 2] {
                let (c, _, _) = drawn_contrast(&m, k, s);
                got.push((format!("{name} {state} @{s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("glass/logon-contrast", &got);
}

#[test]
fn the_badge_draws_the_focus_on_the_tiles() {
    crate::pins::fonts();
    let mut m = Logon::new(Interface::Glass, users(2), true, None);
    m.pick_user(None);
    m.layout = Some("EN".into());
    let badge = |m: &Logon| {
        let (c, l) = drawn(m, 1);
        fnv(&c.copy_rect(l.rect(Part::Layout).unwrap()))
    };
    let rest = badge(&m);
    for _ in 0..3 {
        m.key(LogonKey::Tab { back: false });
    }
    assert_eq!(m.focus, Part::Layout);
    assert_ne!(badge(&m), rest, "the focused badge lights");
}

/// A tile with Ease of Access offered: at rest, focused, hot, pressed, and beside the badge.
fn ease_states() -> Vec<(&'static str, Logon)> {
    let mut rest = tile();
    rest.ease_of_access = true;
    let mut focused = rest.clone();
    focused.focus = Part::EaseOfAccess;
    let mut hot = rest.clone();
    hot.lit = Some((Part::EaseOfAccess, Interaction::Hot));
    let mut pressed = rest.clone();
    pressed.lit = Some((Part::EaseOfAccess, Interaction::Pressed));
    let mut badge = rest.clone();
    badge.layout = Some("EN".into());
    vec![
        ("ease of access", rest),
        ("ease of access focused", focused),
        ("ease of access hot", hot),
        ("ease of access pressed", pressed),
        ("ease of access and badge", badge),
    ]
}

#[test]
fn glass_ease_of_access_pins_at_scale_1_and_2() {
    use crate::glass::contrast::Contrast;
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, m) in ease_states() {
        for s in [1, 2] {
            got.push((format!("{name} @{s}"), fnv(&drawn(&m, s).0)));
            let (c, _, _) = drawn_contrast(&m, Contrast::Black, s);
            got.push((format!("black {name} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("glass/logon-ease", &got);
}

#[test]
fn ease_of_access_sits_bottom_left_and_moves_the_badge_right() {
    let states = ease_states();
    let (_, l) = drawn(&states[4].1, 1);
    let ease = l.rect(Part::EaseOfAccess).expect("Ease of Access");
    let power = l.rect(Part::Power).unwrap();
    assert_eq!((ease.x, ease.y, ease.height), (EDGE, power.y, power.height));
    let badge = l.rect(Part::Layout).unwrap();
    assert_eq!((badge.x, badge.y), (ease.right() + EASE_GAP, ease.y));
    let mut plain = tile();
    plain.layout = Some("EN".into());
    assert_eq!(drawn(&plain, 1).1.rect(Part::Layout).unwrap().x, EDGE);
}
