use super::*;
use crate::blue::powerpanel::TILE_STATES;
use crate::blue::{Tone, Variant};
use crate::interface::Interface;
use crate::interfaces::blue_theme;
use crate::logon::{LogonKey, LogonUser, PowerAction, hit};
use crate::style::TextSpec;

const OUTPUT: Rect = Rect::new(0, 0, 1024, 768);

use crate::pins::fnv;

fn alpha(p: u32) -> u32 {
    p >> 24
}

fn luma(p: u32) -> u32 {
    let [b, g, r, _] = p.to_le_bytes();
    (299 * r as u32 + 587 * g as u32 + 114 * b as u32) / 1000
}

fn users() -> Vec<LogonUser> {
    [
        ("alice", "Alice Liddell"),
        ("bob", ""),
        ("carol", "Carol Shaw"),
    ]
    .into_iter()
    .enumerate()
    .map(|(i, (name, real))| LogonUser {
        name: name.into(),
        real_name: real.into(),
        picture: (i == 0).then(|| userpic::draw(userpic::ALL[5], 96)),
        note: (i == 1).then_some(UserNote::LoggedOn),
        stock: i,
    })
    .collect()
}

fn states() -> Vec<(&'static str, Logon)> {
    let rest = Logon::new(Interface::Blue, users(), true, Some("carol"));
    let mut hot = rest.clone();
    hot.lit = Some((Part::Tile(0), Interaction::Hot));
    let mut open = rest.clone();
    open.click(Part::Tile(1));
    let mut message = open.clone();
    message.key(LogonKey::Text("x"));
    message.fail(strings::incorrect());
    message.caps_lock = true;
    message.layout = Some("EN".into());
    let mut badge = open.clone();
    badge.layout = Some("EN".into());
    badge.focus = Part::Layout;
    let mut busy = open.clone();
    busy.key(LogonKey::Text("hunter2"));
    busy.set_busy(true);
    let typed = Logon::new(Interface::Blue, Vec::new(), false, None);
    let mut over_picture = rest.clone();
    over_picture.over_picture = true;
    vec![
        ("tiles at rest", rest),
        ("tile hot", hot),
        ("tile open empty", open),
        ("tile open with message", message),
        ("tile open with the badge focused", badge),
        ("busy", busy),
        ("typed", typed),
        ("admin shut down", admin(PowerAction::PowerOff, "")),
        ("admin restart filled", admin(PowerAction::Reboot, "anna")),
        ("shutting down", going_down()),
        ("remote note", remote()),
        ("tiles over a picture", over_picture),
    ]
}

/// The administrator's form for `action` over the tiles, with `name` typed and a password.
fn admin(action: PowerAction, name: &str) -> Logon {
    let mut m = Logon::new(Interface::Blue, users(), true, Some("carol"));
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
    let mut m = Logon::new(Interface::Blue, users(), true, Some("carol"));
    m.users[0].note = Some(UserNote::Remote);
    m
}

fn drawn(m: &Logon, v: impl Into<Tone>, s: i32) -> (Canvas, LogonLayout) {
    shown(m, v, s, Show::All)
}

/// Draws the wordmark in Tahoma Bold, since its own faces are whichever the machine installs.
fn shown(m: &Logon, v: impl Into<Tone>, s: i32, show: Show) -> (Canvas, LogonLayout) {
    shown_at(m, v, s, 100, show)
}

/// [`shown`] with the text at `pct` percent.
fn shown_at(m: &Logon, v: impl Into<Tone>, s: i32, pct: u32, show: Show) -> (Canvas, LogonLayout) {
    let t = v.into();
    let theme = crate::interfaces::blue_theme_in(t.variant, t.dark)
        .with_text_size(pct)
        .scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let title = TextRenderer::load(
        &TextSpec {
            family: vec!["Tahoma".into()],
            family_sizes: Vec::new(),
            ..title_text()
        }
        .font(),
    );
    let l = layout(m, &theme, &text, OUTPUT);
    let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
    draw_titled(&mut c, m, &l, &theme, text.for_output(s), &title, s, show);
    (c, l)
}

#[test]
fn blue_logon_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    let v = Variant::Blue;
    for (name, m) in states() {
        for s in [1, 2] {
            got.push((format!("{v:?} {name} @{s}"), fnv(&drawn(&m, v, s).0)));
        }
    }
    let mut caps = admin(PowerAction::PowerOff, "");
    caps.caps_lock = true;
    for pct in [125, 150] {
        for s in [1, 2] {
            let (c, _) = shown_at(&caps, v, s, pct, Show::All);
            let name = format!("{v:?} admin shut down caps lock {pct}% @{s}");
            got.push((name, fnv(&c)));
        }
    }
    crate::pins::check("blue/logon", &got);
}

#[test]
fn the_focused_badge_wears_a_soft_ring_in_every_scheme() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for v in Variant::ALL {
        let sc = v.scheme();
        for s in [1, 2] {
            let rest = badge_box(sc.welcome_band, None, s);
            let focused = badge_box(sc.welcome_band, Some(sc.welcome_text), s);
            assert_ne!(fnv(&rest), fnv(&focused), "{v:?} @{s}: the focus shows");
            assert!(alpha(focused.get(0, 0)) < 16, "{v:?} @{s}: clear corner");
            let mid = BADGE * s / 2;
            assert_eq!(
                focused.get(mid, 0),
                sc.welcome_text.argb(),
                "{v:?} @{s}: ring"
            );
            assert_eq!(
                focused.get(mid, mid),
                sc.welcome_band.argb(),
                "{v:?} @{s}: fill"
            );
            if s == 2 {
                let soft = (0..BADGE * s).any(|i| (1..255).contains(&alpha(focused.get(i, i))));
                assert!(soft, "{v:?}: the rounded corner is anti-aliased");
            }
            got.push((format!("{v:?} badge @{s}"), fnv(&rest)));
            got.push((format!("{v:?} badge focused @{s}"), fnv(&focused)));
        }
    }
    crate::pins::check("blue/logon-badge", &got);
}

#[test]
fn blue_tiles_have_clear_corners_and_soft_edges_at_2() {
    let frame = Color::rgb(0xFF, 0xFF, 0xFF);
    for d in [1, 2] {
        let pic = userpic::draw(userpic::ALL[0], (PICTURE * d) as u32);
        let f = framed(&pic, frame, d);
        let n = FRAMED * d;
        assert_eq!((f.width, f.height), (n as u32, n as u32), "54 design px");
        for (x, y) in [(0, 0), (n - 1, 0), (0, n - 1), (n - 1, n - 1)] {
            assert!(alpha(f.get(x, y)) < 40, "d={d}: corner ({x}, {y}) is clear");
        }
        assert_eq!(f.get(0, n / 2), frame.argb(), "d={d}: the rim");
        assert_eq!(
            alpha(f.get(n / 2, n / 2)),
            255,
            "d={d}: the picture is opaque"
        );

        let all: Vec<Canvas> = TILE_STATES.iter().map(|&st| go(st, d)).collect();
        for (i, a) in all.iter().enumerate() {
            assert!(
                alpha(a.get(0, 0)) < 40,
                "d={d}: the arrow's corner is clear"
            );
            for b in &all[i + 1..] {
                assert_ne!(a.pixels, b.pixels, "d={d}: arrow states differ");
            }
        }
        let mid = GO * d / 2;
        assert_eq!(alpha(all[0].get(mid, 2 * d)), 255, "the arrow is opaque");
        assert!(
            alpha(all[4].get(mid, 2 * d)) < 128,
            "a greyed arrow lets the field through"
        );

        if d == 2 {
            let soft = |c: &Canvas| {
                (0..8)
                    .flat_map(|y| (0..8).map(move |x| (x, y)))
                    .filter(|&(x, y)| (1..255).contains(&alpha(c.get(x, y))))
                    .count()
            };
            assert!(soft(&f) >= 4, "the frame's corner is smooth at 2");
            assert!(soft(&all[0]) >= 4, "the arrow's edge is smooth at 2");
        }
    }
}

#[test]
fn the_navy_twin_draws_its_own_backdrop_after_the_light_scheme() {
    let m = remote();
    let twin = Tone::new(Variant::Blue, true);
    let (light, _) = drawn(&m, Variant::Blue, 1);
    let (dark, _) = drawn(&m, twin, 1);
    assert_eq!(light.get(2, 2), Variant::Blue.scheme().welcome_band.argb());
    assert_eq!(dark.get(2, 2), twin.scheme().welcome_band.argb());
}

#[test]
fn a_tiles_band_is_rounded_on_the_left_and_fades_out_to_the_right() {
    let sc = Variant::Blue.scheme();
    for d in [1, 2] {
        let b = band(sc, 200, TILE_H, d);
        let (w, h) = (200 * d, TILE_H * d);
        assert!(
            alpha(b.get(0, 0)) < 40,
            "d={d}: the top-left corner is clear"
        );
        assert_eq!(
            b.get(0, h / 2),
            sc.welcome_tile_hot.argb(),
            "d={d}: the hot colour at the left"
        );
        assert_eq!(alpha(b.get(w - 1, 0)), 0, "d={d}: the right end is gone");
    }
}

#[test]
fn the_bands_and_the_field_take_each_schemes_colours() {
    for v in Variant::ALL {
        let sc = v.scheme();
        let b = backdrop(sc, 400, 600, 1);
        assert_eq!(b.get(200, 10), sc.welcome_band.argb(), "{v:?}: top band");
        assert_eq!(
            b.get(200, 590),
            sc.welcome_band.argb(),
            "{v:?}: bottom band"
        );
        assert_ne!(
            b.get(200, TOP_H - 1),
            sc.welcome_band.argb(),
            "{v:?}: the top band's lit rule"
        );
        assert!(
            luma(b.get(80, 200)) > luma(b.get(399, 500)),
            "{v:?}: the glow side is brighter than the far side"
        );
    }
}

#[test]
fn over_a_picture_the_field_dims_it_and_the_bands_stay() {
    let mut m = Logon::new(Interface::Blue, users(), true, None);
    m.over_picture = true;
    for s in [1, 2] {
        let (c, l) = drawn(&m, Variant::Blue, s);
        let sc = Variant::Blue.scheme();
        let f = frame(l.output);
        let mark_side = (f.middle.x + 8) * s;
        for y in [
            f.middle.y + 4,
            f.middle.y + f.middle.height / 2,
            f.bottom.y - 4,
        ] {
            assert_eq!(
                c.get(mark_side, y * s),
                u32::from(PICTURE_DIM) << 24,
                "@{s}: the field at {y} is translucent black"
            );
        }
        assert_eq!(
            c.get(mark_side, 10 * s),
            sc.welcome_band.argb(),
            "@{s}: top band"
        );
        assert_eq!(
            c.get(mark_side, (OUTPUT.height - 10) * s),
            sc.welcome_band.argb(),
            "@{s}: bottom band"
        );
        let rule = c.get(f.split * s, (f.middle.y + f.middle.height / 2) * s);
        assert!(
            alpha(rule) > u32::from(PICTURE_DIM),
            "@{s}: the middle rule stays"
        );
    }
}

/// `m` drawn at `s` over a picture of one colour, `picture`.
fn laid_over(m: &Logon, picture: Color, s: i32) -> (Canvas, LogonLayout) {
    let (screen, l) = drawn(m, Variant::Blue, s);
    let mut c = Canvas::new(screen.width, screen.height);
    c.fill_rect(c.bounds(), picture);
    c.blit_over(0, 0, &screen);
    (c, l)
}

/// The WCAG contrast ratio of two opaque pixels.
fn contrast(a: u32, b: u32) -> f64 {
    let lum = |p: u32| {
        let [b, g, r, _] = p.to_le_bytes();
        let lin = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b)
    };
    let (hi, lo) = (lum(a).max(lum(b)), lum(a).min(lum(b)));
    (hi + 0.05) / (lo + 0.05)
}

#[test]
fn every_schemes_text_is_4_5_to_1_on_the_glow_the_field_and_a_hot_tile() {
    for v in Variant::ALL {
        let sc = v.scheme();
        for (what, ground) in [
            ("glow", sc.welcome_glow),
            ("field", sc.welcome_field),
            ("hot tile", sc.welcome_tile_hot),
        ] {
            let ratio = sc.welcome_text.contrast(ground);
            assert!(
                ratio >= 4.5,
                "{v:?}: the text is 4.5:1 on the {what}, got {ratio:.2}"
            );
        }
    }
}

#[test]
fn over_a_bright_or_dark_picture_the_text_reads_with_no_dark_rim() {
    crate::pins::fonts();
    let mut m = Logon::new(Interface::Blue, users(), true, None);
    m.over_picture = true;
    let ink = Variant::Blue.scheme().welcome_text.argb();
    let mut got = Vec::new();
    for (name, picture) in [
        ("bright", Color::rgb(0xFF, 0xF4, 0xC8)),
        ("dark", Color::rgb(0x18, 0x20, 0x30)),
    ] {
        for s in [1, 2] {
            let (c, l) = laid_over(&m, picture, s);
            got.push((format!("tiles over a {name} picture @{s}"), fnv(&c)));
            let f = frame(l.output);
            let field = c.get((f.middle.x + 8) * s, (f.middle.y + 4) * s);
            assert!(
                contrast(ink, field) >= 3.0,
                "{name} @{s}: the text reads on the field, {:.2}",
                contrast(ink, field)
            );
            let darker = ((f.middle.y * s)..(f.bottom.y * s))
                .flat_map(|y| (0..f.split * s).map(move |x| (x, y)))
                .filter(|&(x, y)| luma(c.get(x, y)) + 1 < luma(field))
                .count();
            assert_eq!(
                darker, 0,
                "{name} @{s}: the white mark and text lay nothing darker than the field"
            );
        }
    }
    crate::pins::check("blue/logon_over_picture", &got);
}

#[test]
fn blue_hit_finds_tiles_and_turn_off() {
    let mid = |r: Rect| (r.x + r.width / 2, r.y + r.height / 2);
    let states = states();
    let (_, rest) = &states[0];
    let theme = blue_theme(Variant::Blue);
    let text = TextRenderer::load(&theme.fonts);
    let l = layout(rest, &theme, &text, OUTPUT);
    let split = OUTPUT.width / 2;
    for i in 0..3 {
        let r = l.rect(Part::Tile(i)).expect("each user has a tile");
        assert!(r.x > split, "tile {i} sits right of the middle rule");
        let (x, y) = mid(r);
        assert_eq!(hit(&l, x, y), Some(Part::Tile(i)));
    }
    let power = l.rect(Part::Power).unwrap();
    assert!(power.y >= OUTPUT.bottom() - BOTTOM_H, "in the bottom band");
    let (x, y) = mid(power);
    assert_eq!(hit(&l, x, y), Some(Part::Power));
    assert_eq!(hit(&l, split / 2, OUTPUT.height / 2), None, "the mark side");

    let (_, open) = &states[2];
    let l = layout(open, &theme, &text, OUTPUT);
    let tile = l.rect(Part::Tile(1)).unwrap();
    for part in [Part::Password, Part::Submit] {
        let r = l.rect(part).unwrap();
        assert!(tile.contains(r.x, r.y), "{part:?} opens inside the tile");
        let (x, y) = mid(r);
        assert_eq!(hit(&l, x, y), Some(part));
    }
    assert_eq!(hit(&l, tile.x + 4, tile.y + 4), Some(Part::Tile(1)));
    let below = l.rect(Part::Tile(2)).unwrap();
    assert!(
        below.y >= tile.bottom(),
        "the open tile pushes the next one down"
    );
}

#[test]
fn turn_off_and_switch_user_show_their_whole_words_at_every_scale_and_text_size() {
    let user = users().remove(0);
    let m = Logon::locked(Interface::Blue, user, true, true);
    for s in [1, 2, 3] {
        for pct in [100, 125, 150, 200] {
            let theme = blue_theme(Variant::Blue).with_text_size(pct).scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            let l = layout(&m, &theme, &text, OUTPUT);
            for (part, words) in [
                (Part::Power, strings::turn_off()),
                (Part::SwitchUser, switch_label()),
            ] {
                let r = l.rect(part).expect("the lock offers both");
                let room = (r.width - POWER - POWER_GAP) * s;
                let drawn = text
                    .for_output(s)
                    .measure(&words, false, design_px(&theme) * s as u32);
                assert!(
                    drawn <= room,
                    "{part:?} at scale {s}, {pct}%: {drawn} px of words in {room} px"
                );
            }
        }
    }
}

#[test]
fn blue_insets_double_exactly_at_scale_2() {
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    let rim = Color::rgb(0x12, 0x34, 0x56);
    for d in [1, 2] {
        let pic = userpic::draw(userpic::ALL[1], (PICTURE * d) as u32);
        let f = framed(&pic, rim, d);
        let row = FRAMED * d / 2;
        let rim_w = (0..FRAMED * d)
            .take_while(|&x| f.get(x, row) == rim.argb())
            .count() as i32;
        assert_eq!(rim_w, FRAME * d, "d={d}: the picture frame's rim");

        let field = field_box(white, rim, 40, FIELD_H, d);
        let row = FIELD_H * d / 2;
        let line = (0..40 * d)
            .take_while(|&x| field.get(x, row) == rim.argb())
            .count() as i32;
        assert_eq!(line, d, "d={d}: the field's rim");
    }

    let (_, open) = &states()[2];
    let (one, l) = drawn(open, Variant::Blue, 1);
    let (two, _) = drawn(open, Variant::Blue, 2);
    let r = l.rect(Part::Password).unwrap();
    let window = blue_theme(Variant::Blue).colors.window.argb();
    let y = r.y + r.height / 2;
    assert_ne!(one.get(r.x, y), window, "the rim at 1");
    assert_eq!(one.get(r.x + 1, y), window, "the fill one in at 1");
    assert_ne!(two.get(2 * r.x + 1, 2 * y), window, "the rim at 2");
    assert_eq!(two.get(2 * r.x + 2, 2 * y), window, "the fill two in at 2");
}

fn many(n: usize) -> Vec<LogonUser> {
    (0..n)
        .map(|i| LogonUser {
            name: format!("user{i}"),
            real_name: String::new(),
            picture: None,
            note: None,
            stock: i,
        })
        .collect()
}

fn tiles_shown(l: &LogonLayout) -> Vec<usize> {
    l.parts
        .iter()
        .filter_map(|&(p, _)| match p {
            Part::Tile(i) => Some(i),
            _ => None,
        })
        .collect()
}

#[test]
fn the_focused_and_the_open_tile_stay_in_view_on_a_short_output() {
    let short = Rect::new(0, 0, 960, 540);
    let theme = blue_theme(Variant::Blue);
    let text = TextRenderer::load(&theme.fonts);
    let mut m = Logon::new(Interface::Blue, many(8), true, None);
    for _ in 0..7 {
        m.key(LogonKey::Down);
    }
    assert_eq!(m.focus, Part::Tile(7));
    let l = layout(&m, &theme, &text, short);
    assert!(l.rect(Part::Tile(7)).is_some(), "the focused last tile");
    m.key(LogonKey::Enter);
    assert_eq!(m.screen, Screen::Tile(7));
    let l = layout(&m, &theme, &text, short);
    assert!(l.rect(Part::Tile(7)).is_some(), "the open last tile");
    assert!(l.rect(Part::Password).is_some(), "the open tile's field");
}

#[test]
fn column_is_how_many_tiles_the_output_shows() {
    let theme = blue_theme(Variant::Blue);
    let text = TextRenderer::load(&theme.fonts);
    for output in [
        Rect::new(0, 0, 960, 540),
        OUTPUT,
        Rect::new(0, 0, 1920, 1080),
    ] {
        let n = column(&theme, output);
        let m = Logon::new(Interface::Blue, many(12), true, None);
        let l = layout(&m, &theme, &text, output);
        assert_eq!(tiles_shown(&l).len(), n, "{output:?}");
    }
    assert!(column(&theme, Rect::new(0, 0, 960, 540)) < crate::logon::COLUMN);
}

#[test]
fn alt_underlines_the_typed_screens_labels() {
    crate::pins::fonts();
    for s in [1, 2] {
        let mut m = Logon::new(Interface::Blue, Vec::new(), false, None);
        let (plain, l) = drawn(&m, Variant::Blue, s);
        m.key(LogonKey::Alt);
        let (cued, _) = drawn(&m, Variant::Blue, s);
        let changed: Vec<(i32, i32)> = (0..plain.height as i32)
            .flat_map(|y| (0..plain.width as i32).map(move |x| (x, y)))
            .filter(|&(x, y)| plain.get(x, y) != cued.get(x, y))
            .collect();
        let line = lines(blue_theme(Variant::Blue).text).line;
        let labels = [Part::Name, Part::Password].map(|part| {
            let f = l.rect(part).unwrap();
            Rect::new(f.x, f.y - line, f.width, line).scaled(s)
        });
        for (part, r) in [Part::Name, Part::Password].iter().zip(labels) {
            assert!(
                changed.iter().any(|&(x, y)| r.contains(x, y)),
                "{part:?}'s label is underlined at {s}"
            );
        }
        assert!(
            (changed.iter()).all(|&(x, y)| labels.iter().any(|r| r.contains(x, y))),
            "only the labels change at {s}"
        );
    }
}

#[test]
fn caps_lock_goes_under_the_field_on_both_screens() {
    for m in [states().remove(2).1, states().remove(5).1] {
        let (off, l) = drawn(&m, Variant::Blue, 1);
        let mut caps = m.clone();
        caps.caps_lock = true;
        let (on, _) = drawn(&caps, Variant::Blue, 1);
        let field = l.rect(Part::Password).unwrap();
        let row = field.y..field.bottom();
        let under = field.bottom()..field.bottom() + 2 * LINE;
        let differs = |ys: std::ops::Range<i32>| {
            ys.flat_map(|y| (field.x..OUTPUT.width).map(move |x| (x, y)))
                .any(|(x, y)| off.get(x, y) != on.get(x, y))
        };
        assert!(!differs(row), "{:?}: nothing beside the field", m.screen);
        assert!(differs(under), "{:?}: the notice under it", m.screen);
    }
}

#[test]
fn the_backdrop_is_kept_for_each_output_size() {
    let sc = Variant::Blue.scheme();
    let a = cached_backdrop(sc, 64, 48, 1, true);
    let b = cached_backdrop(sc, 80, 60, 1, true);
    assert!(
        Rc::ptr_eq(&a, &cached_backdrop(sc, 64, 48, 1, true)),
        "the first size"
    );
    assert!(
        Rc::ptr_eq(&b, &cached_backdrop(sc, 80, 60, 1, true)),
        "the second size"
    );
    let clear = cached_backdrop(sc, 64, 48, 1, false);
    assert!(
        !Rc::ptr_eq(&a, &clear),
        "over a picture, a backdrop of its own"
    );
}

fn locked_states() -> Vec<(&'static str, Logon)> {
    let user = users().remove(0);
    let rest = Logon::locked(Interface::Blue, user.clone(), true, true);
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
    let mut switch_hot = rest.clone();
    switch_hot.lit = Some((Part::SwitchUser, Interaction::Hot));
    let mut arrow = rest.clone();
    arrow.focus = Part::Submit;
    let alone = Logon::locked(Interface::Blue, user.clone(), false, true);
    let powerless = Logon::locked(Interface::Blue, user, true, false);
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
        ("locked switch user hot", switch_hot),
        ("locked without power", powerless),
        ("locked without switch user", alone),
    ]
}

/// `lines` hold the Caps Lock notice when it shows, then the text shown whole: no line is cut.
/// At 125% the longest IPv6 address is wider than the area and breaks inside itself.
fn assert_whole(m: &Logon, lines: &[crate::text::Cut], what: &str) {
    let got: Vec<&str> = lines.iter().map(|l| &*l.text).collect();
    let bare = |s: String| s.replace(' ', "");
    let want = crate::logon::tests::whole(m);
    assert_eq!(bare(got.concat()), bare(want), "{what}: {got:?}");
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
                let theme = crate::interfaces::blue_theme_in(Variant::Blue, false)
                    .with_text_size(pct)
                    .scaled(s);
                let text = TextRenderer::load(&theme.fonts);
                let l = layout(&m, &theme, &text, OUTPUT);
                let field = l.rect(Part::Password).expect("the lock's field");
                let k = lines(theme.text);
                let px = design_px(&theme) * s as u32;
                let lines = said_lines(&m, &l, field, k, text.for_output(s), px, s);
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
    let many: Vec<LogonUser> = (users().into_iter().cycle().take(12).enumerate())
        .map(|(i, u)| LogonUser {
            name: format!("user{i}"),
            ..u
        })
        .collect();
    for (pct, s) in [100, 125, 150].into_iter().flat_map(|p| [(p, 1), (p, 2)]) {
        let theme = crate::interfaces::blue_theme_in(Variant::Blue, false)
            .with_text_size(pct)
            .scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        for output in [OUTPUT, Rect::new(0, 0, 800, 600)] {
            for (tile, users) in [(None, vec![]), (Some(1), users()), (Some(7), many.clone())] {
                let mut m = Logon::new(Interface::Blue, users, true, Some("jo"));
                m.column = column(&theme, output);
                if let Some(i) = tile {
                    m.click(Part::Tile(i));
                }
                for (what, m) in crate::logon::tests::asked_for_a_new_password(&m) {
                    let what = format!("{pct}% @{s} {output:?} tile {tile:?} {what}");
                    let l = layout(&m, &theme, &text, output);
                    let field = l.rect(Part::Password).expect("a field");
                    let k = lines(theme.text);
                    let px = design_px(&theme) * s as u32;
                    let lines = said_lines(&m, &l, field, k, text.for_output(s), px, s);
                    assert_whole(&m, &lines, &what);
                    let end = field.bottom() + ROW_GAP + lines.len() as i32 * k.line;
                    let middle = frame(output).middle.bottom();
                    assert!(end <= middle, "{what}: {end} in the bottom band");
                    let tiles = l.parts.iter().filter(|(p, _)| matches!(p, Part::Tile(_)));
                    for (p, r) in tiles {
                        assert!(r.bottom() <= middle, "{what}: {p:?} in the bottom band");
                    }
                }
            }
        }
    }
}

#[test]
fn blue_lock_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    let v = Variant::Blue;
    for (name, m) in locked_states() {
        for s in [1, 2] {
            got.push((format!("{v:?} {name} @{s}"), fnv(&drawn(&m, v, s).0)));
        }
    }
    crate::pins::check("blue/logon-locked", &got);
}

/// The focused arrow wears the dotted rectangle Turn off computer wears, `FOCUS_PAD` px round
/// it, and nothing else changes but the arrow's own shade and the field it took the focus from.
#[test]
fn the_focused_arrow_wears_a_dotted_rectangle() {
    let rest = Logon::locked(Interface::Blue, users().remove(0), true, true);
    let mut focused = rest.clone();
    focused.focus = Part::Submit;
    for s in [1, 2] {
        let (before, l) = drawn(&rest, Variant::Blue, s);
        let (after, _) = drawn(&focused, Variant::Blue, s);
        let go = l.rect(Part::Submit).expect("the arrow");
        let ring = go.inset(-FOCUS_PAD).scaled(s);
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
        let ink = |x, y| after.get(x, y) != before.get(x, y);
        let dots = (ring.x..ring.right()).filter(|&x| ink(x, ring.y)).count() as i32;
        assert!(
            dots * 3 > ring.width && dots * 3 < 2 * ring.width,
            "@{s}: a dotted top edge, {dots} of {} px",
            ring.width
        );
    }
}

#[test]
fn the_blue_lock_opens_its_one_tile_and_ends_the_bottom_band_with_switch_user() {
    let states = locked_states();
    let (_, l) = drawn(&states[0].1, Variant::Blue, 1);
    assert_eq!(tiles_shown(&l), [0], "only the locked user's tile");
    let tile = l.rect(Part::Tile(0)).unwrap();
    assert!(
        tile.height >= open_height(true, lines(blue_theme(Variant::Blue).text), MESSAGE_LINES),
        "the tile stands open with its Locked line"
    );
    let switch = l.rect(Part::SwitchUser).expect("Switch User");
    let power = l.rect(Part::Power).unwrap();
    assert_eq!(
        switch.right(),
        OUTPUT.right() - POWER_X,
        "at the band's right end"
    );
    assert_eq!(
        (switch.y, switch.height),
        (power.y, power.height),
        "level with Turn off"
    );
    assert_eq!(hit(&l, switch.x + 2, switch.y + 2), Some(Part::SwitchUser));
    let (_, alone) = states.last().unwrap();
    assert_eq!(
        drawn(alone, Variant::Blue, 1).1.rect(Part::SwitchUser),
        None
    );
    let drawn_all: Vec<u64> = (states.iter())
        .map(|(_, m)| fnv(&drawn(m, Variant::Blue, 1).0))
        .collect();
    for (i, a) in drawn_all.iter().enumerate() {
        assert!(!drawn_all[i + 1..].contains(a), "{} repeats", states[i].0);
    }
}

#[test]
fn a_user_without_a_picture_gets_the_stock_picture_of_its_place_in_the_list() {
    crate::pins::fonts();
    let lock = |stock, picture| {
        let user = LogonUser {
            name: "dave".into(),
            real_name: String::new(),
            picture,
            note: None,
            stock,
        };
        let m = Logon::locked(Interface::Blue, user, true, true);
        fnv(&drawn(&m, Variant::Blue, 1).0)
    };
    let third = userpic::draw(userpic::ALL[2], PICTURE as u32);
    assert_eq!(
        lock(2, None),
        lock(0, Some(third)),
        "the third stock picture"
    );
    assert_ne!(lock(2, None), lock(0, None));
}

#[test]
fn the_blue_chrome_is_the_same_on_every_screen_and_holds_no_column() {
    let tiles = Logon::new(Interface::Blue, users(), true, None);
    let mut tile = tiles.clone();
    tile.click(Part::Tile(1));
    let mut typed = Logon::new(Interface::Blue, Vec::new(), true, None);
    typed.key(LogonKey::Text("carol"));
    for v in [Variant::Blue, Variant::Olive] {
        let (chrome, l) = shown(&tiles, v, 1, Show::Chrome);
        for m in [&tile, &typed] {
            assert!(
                shown(m, v, 1, Show::Chrome).0.pixels == chrome.pixels,
                "{v:?}: the chrome draws as on the tiles"
            );
        }
        assert!(
            chrome.pixels != drawn(&tiles, v, 1).0.pixels,
            "{v:?}: the tiles are left out"
        );
        let all_but = shown(&tiles, v, 1, Show::AllBut(Part::Tile(0))).0;
        assert!(
            all_but.pixels == drawn(&tiles, v, 1).0.pixels,
            "{v:?}: no frame is carried"
        );
        let backdrop = backdrop(v.scheme(), OUTPUT.width, OUTPUT.height, 1);
        let r = l.rect(Part::Tile(0)).unwrap();
        let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
        assert_eq!(
            chrome.get(x, y),
            backdrop.get(x, y),
            "{v:?}: the backdrop under a tile"
        );
    }
}

#[test]
fn the_admin_heading_shows_whole_in_a_wider_face_at_every_text_size() {
    let dejavu = |mut t: Theme| {
        t.fonts.family = vec!["DejaVu Sans".into()];
        t
    };
    if !TextRenderer::load(&dejavu(blue_theme(Variant::Blue)).fonts).has_face("DejaVu Sans") {
        crate::pins::skip!("DejaVu Sans is not installed");
    }
    let mut plain = Logon::new(Interface::Blue, Vec::new(), false, None);
    plain.caps_lock = true;
    let mut admin = plain.clone();
    admin.admin(PowerAction::PowerOff);
    for pct in [100, 125, 150, 175, 200] {
        for s in [1, 2] {
            let theme = dejavu(blue_theme(Variant::Blue).with_text_size(pct).scaled(s));
            let text = TextRenderer::load(&theme.fonts);
            let t = text.for_output(s);
            let px = design_px(&theme) * s as u32;
            let heading = crate::text::wrap(t, &strings::admin_shut_down(), TILE_W * s, px);
            let drawn = |m: &Logon| {
                let l = layout(m, &theme, &text, OUTPUT);
                let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
                draw_titled(&mut c, m, &l, &theme, t, &text, s, Show::All);
                (c, l)
            };
            let ((c, l), (base, _)) = (drawn(&admin), drawn(&plain));
            let field = l.rect(Part::Password).unwrap();
            let k = lines(theme.text);
            let n = heading.len() as i32;
            let top = field.bottom() + ROW_GAP + n * k.line;
            assert!(
                top + k.line <= frame(OUTPUT).bottom.y,
                "{pct}% @{s}: above the bottom band"
            );
            let inked = (top * s..(top + k.line) * s)
                .flat_map(|y| (field.x * s..(field.x + TILE_W) * s).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) != base.get(x, y))
                .count();
            assert!(
                inked > 0,
                "{pct}% @{s}: the heading's line {n} of {n} under Caps Lock"
            );
        }
    }
}

#[test]
fn blue_lock_now_playing_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    let v = Variant::Blue;
    for (name, m) in crate::logon::media::tests::states(Interface::Blue) {
        for s in [1, 2] {
            let (mut c, l) = drawn(&m, v, s);
            let theme = blue_theme(v).scaled(s);
            let text = TextRenderer::load(&theme.fonts);
            let text = text.for_output(s);
            crate::interfaces::logon::draw_media(&mut c, &m, &l, &theme, text, s);
            got.push((format!("{v:?} {name} @{s}"), fnv(&c)));
        }
    }
    crate::pins::check("blue/logon-locked-media", &got);
}

#[test]
fn the_user_name_shows_its_start_while_the_password_has_the_focus() {
    let long = "a.very.long.user.name.that.overruns.the.field.".repeat(4);
    let long = long.as_str();
    let form = |name: &str, focus: Part| {
        let mut m = Logon::new(Interface::Blue, Vec::new(), false, Some(name));
        m.focus = focus;
        let (c, l, ..) = drawn(&m, Variant::Blue, 1);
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

/// The tiles with Ease of Access offered, at rest, focused and hot.
fn ease_states() -> Vec<(&'static str, Logon)> {
    let mut rest = Logon::new(Interface::Blue, users(), true, Some("carol"));
    rest.ease_of_access = true;
    let mut focused = rest.clone();
    focused.focus = Part::EaseOfAccess;
    let mut hot = rest.clone();
    hot.lit = Some((Part::EaseOfAccess, Interaction::Hot));
    vec![
        ("ease of access", rest),
        ("ease of access focused", focused),
        ("ease of access hot", hot),
    ]
}

#[test]
fn blue_ease_of_access_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for v in [Variant::Blue, Variant::Olive] {
        for (name, m) in ease_states() {
            for s in [1, 2] {
                got.push((format!("{v:?} {name} @{s}"), fnv(&drawn(&m, v, s).0)));
            }
        }
    }
    crate::pins::check("blue/logon-ease", &got);
}

#[test]
fn ease_of_access_sits_at_the_bottom_bands_right_end_level_with_turn_off() {
    crate::pins::fonts();
    let m = ease_states().remove(0).1;
    let (_, l) = drawn(&m, Variant::Blue, 1);
    let ease = l.rect(Part::EaseOfAccess).expect("Ease of Access");
    let power = l.rect(Part::Power).unwrap();
    assert_eq!((ease.y, ease.height), (power.y, power.height));
    assert_eq!(ease.right(), OUTPUT.right() - POWER_X);
    assert_eq!(hit(&l, ease.x + 4, ease.y + 4), Some(Part::EaseOfAccess));
}
