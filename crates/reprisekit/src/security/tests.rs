use super::*;
use crate::glass::{Settings, Style};
use crate::interfaces::security::{draw_security, security_layout};
use crate::interfaces::theme_with;
use crate::pins::fnv;
use crate::raster::Canvas;
use crate::text::{TextRenderer, split_mnemonic};

const OUTPUT: Rect = Rect::new(0, 0, 1024, 768);

fn page(greyed: &[Item]) -> Security {
    Security::new(Interface::Classic, greyed.to_vec())
}

#[test]
fn it_opens_on_lock_and_tab_walks_classics_rows_round() {
    let mut m = page(&[]);
    assert_eq!(m.focus, Part::Item(Item::Lock));
    let mut seen = vec![m.focus];
    for _ in 0..7 {
        assert_eq!(m.key(Key::Tab { back: false }), Event::Redraw);
        seen.push(m.focus);
    }
    let all: Vec<Part> = (page(&[]).items().into_iter().map(Part::Item))
        .chain([Part::Power, Part::Cancel, Part::Item(Item::Lock)])
        .collect();
    assert_eq!(seen, all);
    m.key(Key::Up);
    assert_eq!(
        m.focus,
        Part::Cancel,
        "Up from the first part wraps to the last"
    );
}

#[test]
fn classics_tab_order_reads_its_buttons_row_by_row() {
    let m = page(&[]);
    let theme = theme_with(m.interface, Default::default(), false, &Settings::default());
    let text = TextRenderer::load(&theme.fonts);
    let l = security_layout(&m, &theme, &text, OUTPUT);
    let mut by_rows = l.parts.clone();
    by_rows.sort_by_key(|&(_, r)| (r.y, r.x));
    let by_rows: Vec<Part> = by_rows.into_iter().map(|(p, _)| p).collect();
    assert_eq!(m.stops(), by_rows);
}

#[test]
fn a_greyed_item_takes_no_focus_key_letter_or_press() {
    let mut m = page(&[Item::SwitchUser, Item::Password]);
    m.key(Key::Down);
    assert_eq!(m.focus, Part::Item(Item::LogOff), "Down skips Switch User");
    m.key(Key::Down);
    assert_eq!(
        m.focus,
        Part::Item(Item::TaskManager),
        "Down skips Change a password"
    );
    assert_eq!(m.key(Key::Letter('p')), Event::None);
    assert_eq!(m.click(Some(Part::Item(Item::SwitchUser))), Event::None);
    assert_eq!(m.hover(Some(Part::Item(Item::Password))), Event::None);
    assert_eq!(m.focus, Part::Item(Item::TaskManager));
}

#[test]
fn disconnect_takes_switch_users_place_and_its_letter() {
    let mut m = page(&[]);
    assert_eq!(m.key(Key::Letter('d')), Event::None);
    m.disconnect = true;
    m.key(Key::Down);
    assert_eq!(m.focus, Part::Item(Item::Disconnect), "Down from Lock");
    assert_eq!(m.key(Key::Enter), Event::Pick(Item::Disconnect));
    assert_eq!(m.key(Key::Letter('d')), Event::Pick(Item::Disconnect));
    assert_eq!(m.key(Key::Letter('s')), Event::None);
    for (look, i, g) in looks() {
        let mut m = Security::new(i, Vec::new());
        let at = drawn(&m, &g, 1).1.rect(Part::Item(Item::SwitchUser));
        m.disconnect = true;
        let l = drawn(&m, &g, 1).1;
        assert_eq!(l.rect(Part::Item(Item::Disconnect)), at, "{look}");
        assert_eq!(l.rect(Part::Item(Item::SwitchUser)), None, "{look}");
    }
}

#[test]
fn enter_letters_and_presses_pick_and_escape_and_cancel_close() {
    let mut m = page(&[]);
    assert_eq!(m.key(Key::Enter), Event::Pick(Item::Lock));
    assert_eq!(m.key(Key::Letter('T')), Event::Pick(Item::TaskManager));
    assert_eq!(m.key(Key::Letter('o')), Event::Pick(Item::LogOff));
    assert_eq!(m.key(Key::Letter('z')), Event::None);
    assert_eq!(m.key(Key::Escape), Event::Close);
    assert_eq!(m.click(Some(Part::Cancel)), Event::Close);
    assert_eq!(m.click(Some(Part::Power)), Event::Power);
    assert_eq!(m.focus, Part::Power, "a press moves the focus");
    assert_eq!(m.click(None), Event::None);
}

#[test]
fn glass_names_the_power_halves_as_the_lock_does_and_each_opens_the_power_choices() {
    use crate::logon::text as logon;
    let mut m = Security::new(Interface::Glass, Vec::new());
    assert_eq!(m.name_of(Part::Power), logon::power_off());
    assert_eq!(m.name_of(Part::PowerMenu), logon::power_options());
    m.focus = Part::Cancel;
    m.key(Key::Tab { back: false });
    assert_eq!(m.focus, Part::Power);
    m.key(Key::Tab { back: false });
    assert_eq!(
        m.focus,
        Part::PowerMenu,
        "Tab visits the arrow after the button"
    );
    assert_eq!(m.key(Key::Enter), Event::Power);
    assert_eq!(m.click(Some(Part::Power)), Event::Power);
    let classic = page(&[]);
    assert!(
        !classic.stops().contains(&Part::PowerMenu),
        "only Glass splits it"
    );
}

#[test]
fn alt_brings_out_the_underlines_for_the_pages_life() {
    let mut m = page(&[]);
    assert!(!m.underlined);
    assert_eq!(m.key(Key::Alt), Event::Redraw);
    assert!(m.underlined);
    assert_eq!(m.key(Key::Alt), Event::None, "they are already out");
    m.key(Key::Down);
    assert!(m.underlined, "and they stay");
}

#[test]
fn hover_redraws_only_on_a_change() {
    let mut m = page(&[]);
    let cancel = Some(Part::Cancel);
    assert_eq!(m.hover(cancel), Event::Redraw);
    assert_eq!(m.hover(cancel), Event::None);
    assert_eq!(m.lit, Some((Part::Cancel, Interaction::Hot)));
    assert_eq!(m.hover(None), Event::Redraw);
    assert_eq!(m.lit, None);
}

/// Each look's theme: Classic, Blue, Glass, and Glass in its Onyx style.
fn looks() -> Vec<(&'static str, Interface, Settings)> {
    let onyx = Settings {
        style: Style::Onyx,
        ..Default::default()
    };
    vec![
        ("classic", Interface::Classic, Settings::default()),
        ("blue", Interface::Blue, Settings::default()),
        ("glass", Interface::Glass, Settings::default()),
        ("onyx", Interface::Glass, onyx),
    ]
}

fn drawn(m: &Security, g: &Settings, s: i32) -> (Canvas, SecurityLayout) {
    let theme = theme_with(m.interface, Default::default(), false, g).scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let l = security_layout(m, &theme, &text, OUTPUT);
    let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
    draw_security(&mut c, m, &l, &theme, text.for_output(s), s);
    (c, l)
}

/// The page at rest, with Cancel under the pointer and Task Manager focused, with Switch User
/// and Change a password greyed, with the focus on Cancel and on the power button, and with the
/// access keys underlined; and with Disconnect in Switch User's place.
fn states(i: Interface) -> Vec<(&'static str, Security)> {
    let rest = Security::new(i, Vec::new());
    let mut lit = rest.clone();
    lit.hover(Some(Part::Cancel));
    lit.focus = Part::Item(Item::TaskManager);
    let greyed = Security::new(i, vec![Item::SwitchUser, Item::Password]);
    let focused = |part| Security {
        focus: part,
        ..rest.clone()
    };
    let (cancel, power) = (focused(Part::Cancel), focused(Part::Power));
    let keys = Security {
        underlined: true,
        ..rest.clone()
    };
    let disconnect = Security {
        disconnect: true,
        ..rest.clone()
    };
    vec![
        ("disconnect", disconnect),
        ("keys", keys),
        ("rest", rest),
        ("lit", lit),
        ("greyed", greyed),
        ("cancel", cancel),
        ("power", power),
    ]
}

/// Glass in High Contrast Black and White, and dark Blue.
fn more_looks() -> Vec<(&'static str, Interface, Settings, bool)> {
    use crate::glass::contrast::Contrast;
    let hc = |c| Settings {
        contrast: Some(c),
        ..Default::default()
    };
    vec![
        (
            "glass hc-black",
            Interface::Glass,
            hc(Contrast::Black),
            false,
        ),
        (
            "glass hc-white",
            Interface::Glass,
            hc(Contrast::White),
            false,
        ),
        ("blue dark", Interface::Blue, Settings::default(), true),
    ]
}

fn drawn_in(m: &Security, g: &Settings, dark: bool, s: i32) -> (Canvas, SecurityLayout) {
    let theme = theme_with(m.interface, Default::default(), dark, g).scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let l = security_layout(m, &theme, &text, OUTPUT);
    let mut c = Canvas::new((OUTPUT.width * s) as u32, (OUTPUT.height * s) as u32);
    draw_security(&mut c, m, &l, &theme, text.for_output(s), s);
    (c, l)
}

#[test]
fn security_page_pins_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (look, i, g) in looks() {
        for (state, m) in states(i) {
            for s in [1, 2] {
                got.push((format!("{look} {state} @{s}"), fnv(&drawn(&m, &g, s).0)));
            }
        }
    }
    for (look, i, g, dark) in more_looks() {
        for (state, m) in states(i) {
            for s in [1, 2] {
                let c = drawn_in(&m, &g, dark, s).0;
                got.push((format!("{look} {state} @{s}"), fnv(&c)));
            }
        }
    }
    crate::pins::check("security", &got);
}

#[test]
fn each_state_draws_apart_and_every_part_lies_on_the_output_apart() {
    for (look, i, g) in looks() {
        let shown: Vec<(&str, u64)> = (states(i).into_iter())
            .map(|(name, m)| (name, fnv(&drawn(&m, &g, 1).0)))
            .collect();
        for (a, x) in &shown {
            for (b, y) in &shown {
                assert!(a == b || x != y, "{look}: {a} and {b} draw alike");
            }
        }
        let (_, l) = drawn(&Security::new(i, Vec::new()), &g, 1);
        let halves = if i == Interface::Glass { 2 } else { 1 };
        assert_eq!(
            l.parts.len(),
            6 + halves,
            "{look}: five items, Cancel and power"
        );
        for (n, &(p, r)) in l.parts.iter().enumerate() {
            assert!(
                OUTPUT.intersect(&r) == r,
                "{look}: {p:?} at {r:?} is on the output"
            );
            for &(q, other) in &l.parts[n + 1..] {
                assert!(!r.intersects(other), "{look}: {p:?} and {q:?} overlap");
            }
            assert_eq!(hit(&l, r.x + r.width / 2, r.y + r.height / 2), Some(p));
        }
    }
}

#[test]
fn a_reader_hears_every_part_with_the_greyed_ones_disabled_and_the_focus_set() {
    let m = Security::new(Interface::Glass, vec![Item::SwitchUser]);
    let theme = theme_with(m.interface, Default::default(), false, &Settings::default());
    let text = TextRenderer::load(&theme.fonts);
    let l = security_layout(&m, &theme, &text, OUTPUT);
    let mut tree = Tree::new(ax::node(Role::Window, OUTPUT));
    let focus = access(&m, &l, &mut tree, crate::access::ROOT);
    assert_eq!(tree.pushed(), 9, "the window and its eight parts");
    assert_eq!(
        focus,
        Some(Tree::id_of(crate::access::ROOT, Part::Item(Item::Lock)))
    );
    for &(p, _) in &l.parts {
        let id = Tree::id_of(crate::access::ROOT, p);
        let n = tree.get(id).expect("a node per part");
        assert_eq!(
            tree.name_of(n),
            Some(split_mnemonic(&m.name_of(p)).0),
            "{p:?}"
        );
        assert_eq!(n.is_disabled(), p == Part::Item(Item::SwitchUser), "{p:?}");
    }
}

#[test]
fn under_high_contrast_glass_draws_the_page_opaque_in_the_scheme() {
    use crate::glass::contrast::Contrast;
    for k in [Contrast::Black, Contrast::White] {
        let g = Settings {
            contrast: Some(k),
            ..Default::default()
        };
        let cs = k.colors();
        for (state, m) in states(Interface::Glass) {
            let (c, l) = drawn_in(&m, &g, false, 1);
            for y in 0..c.height as i32 {
                for x in 0..c.width as i32 {
                    let px = c.get(x, y);
                    assert_eq!(px >> 24, 0xFF, "{k:?} {state}: ({x}, {y}) is opaque");
                    assert!(
                        crate::schemes::in_scheme(&cs, px),
                        "{k:?} {state}: ({x}, {y}) {px:08X} is a scheme colour"
                    );
                }
            }
            if let Part::Item(_) = m.focus {
                let r = l.rect(m.focus).expect("the focused item is laid out");
                let hl = cs.hilight.argb();
                assert_eq!(
                    c.get(r.x + 1, r.y + 1),
                    hl,
                    "{k:?} {state}: the focus is the highlight"
                );
            }
        }
    }
}

#[test]
fn blue_rings_the_focused_power_button_outside_its_tile() {
    let rest = Security::new(Interface::Blue, Vec::new());
    let power = Security {
        focus: Part::Power,
        ..rest.clone()
    };
    let (a, l) = drawn(&rest, &Settings::default(), 1);
    let (b, _) = drawn(&power, &Settings::default(), 1);
    let r = l.rect(Part::Power).expect("Turn off computer is laid out");
    let left = r.x - 3;
    let moved = (r.y..r.bottom()).filter(|&y| a.get(left, y) != b.get(left, y));
    assert!(moved.count() > 4, "a dotted edge left of the tile");
}
