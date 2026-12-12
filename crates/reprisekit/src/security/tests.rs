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
fn it_opens_on_lock_and_tab_walks_the_live_parts_round() {
    let mut m = page(&[]);
    assert_eq!(m.focus, Part::Item(Item::Lock));
    let mut seen = vec![m.focus];
    for _ in 0..7 {
        assert_eq!(m.key(Key::Tab { back: false }), Event::Redraw);
        seen.push(m.focus);
    }
    let all: Vec<Part> = (Item::ALL.into_iter().map(Part::Item))
        .chain([Part::Cancel, Part::Power, Part::Item(Item::Lock)])
        .collect();
    assert_eq!(seen, all);
    m.key(Key::Up);
    assert_eq!(
        m.focus,
        Part::Power,
        "Up from the first part wraps to the last"
    );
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

/// The page at rest, with Cancel under the pointer and Task Manager focused, and with Switch User
/// and Change a password greyed.
fn states(i: Interface) -> Vec<(&'static str, Security)> {
    let rest = Security::new(i, Vec::new());
    let mut lit = rest.clone();
    lit.hover(Some(Part::Cancel));
    lit.focus = Part::Item(Item::TaskManager);
    let greyed = Security::new(i, vec![Item::SwitchUser, Item::Password]);
    vec![("rest", rest), ("lit", lit), ("greyed", greyed)]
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
        assert_eq!(l.parts.len(), 7, "{look}: five items, Cancel and power");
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
    assert_eq!(tree.pushed(), 8, "the window and its seven parts");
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
