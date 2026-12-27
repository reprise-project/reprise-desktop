use super::*;
use crate::access::{Tree, accesskit};
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::pins::fnv;
use crate::theme::FontConfig;
use accesskit::{Role, Toggled};

const PASTE: u32 = 1;
const CUT: u32 = 2;
const COPY: u32 = 3;
const PENCIL: u32 = 4;
const FILL: u32 = 5;
const SIZE: u32 = 6;
const COLOR1: u32 = 7;
const COLOR2: u32 = 8;
const SWATCHES: u32 = 9;
const EDIT_COLORS: u32 = 10;
const ZOOM_IN: u32 = 11;
const STATUS: u32 = 12;
const TEXT_BAR: u32 = 13;
const SAVE: u32 = 20;
const UNDO: u32 = 21;

fn square(side: i32, s: i32) -> Icon {
    let mut g = Canvas::with_scale(side as u32, side as u32, s);
    g.fill_rect(Rect::new(3, 3, side - 6, side - 6), Color::rgb(0xFF, 0xFF, 0xFF));
    Icon::Mask(g)
}

fn swatch(v: u8) -> Icon {
    Icon::Swatch(Color::rgb(v, v / 2, 0x40))
}

fn sample(s: i32) -> Ribbon {
    let b = |id, label: &str, kind| Command::new(id, label, kind);
    let tool = |id, label: &str, on, tip: &str| {
        b(id, label, Kind::Toggle(on)).size(Size::Bare).icon(square(16, s)).tip(tip)
    };
    let colors =
        (0..12u8).map(|i| (Color::rgb(20 * i, 255 - 20 * i, 128), format!("Colour {i}"))).collect();
    let home = Tab {
        label: "Home".into(),
        tip: "H".into(),
        groups: vec![
            Group {
                label: "Clipboard".into(),
                icon: swatch(0x80),
                tip: "ZC".into(),
                commands: vec![
                    b(PASTE, "Paste", Kind::Split(vec![MenuItem::item("Paste from")]))
                        .size(Size::Large)
                        .icon(square(32, s))
                        .tip("V"),
                    b(CUT, "Cut", Kind::Button).icon(square(16, s)).tip("X"),
                    b(COPY, "Copy", Kind::Button).icon(square(16, s)).tip("C"),
                ],
            },
            Group {
                label: "Tools".into(),
                icon: swatch(0x60),
                tip: "ZT".into(),
                commands: vec![
                    tool(PENCIL, "Pencil", true, "P"),
                    tool(FILL, "Fill", false, "F"),
                    tool(30, "Text", false, "T"),
                    tool(31, "Eraser", false, "E"),
                    tool(32, "Picker", false, "K"),
                    tool(33, "Magnifier", false, "M"),
                ],
            },
            Group {
                label: "Size".into(),
                icon: swatch(0x40),
                tip: "ZS".into(),
                commands: vec![
                    b(
                        SIZE,
                        "Size",
                        Kind::Menu(vec![MenuItem::item("1 px"), MenuItem::item("2 px")]),
                    )
                    .size(Size::Large)
                    .icon(square(32, s))
                    .tip("SZ"),
                ],
            },
            Group {
                label: "Colors".into(),
                icon: swatch(0x20),
                tip: "ZO".into(),
                commands: vec![
                    b(COLOR1, "Color 1", Kind::Toggle(true))
                        .size(Size::Large)
                        .icon(Icon::Swatch(Color::rgb(0, 0, 0)))
                        .tip("1"),
                    b(COLOR2, "Color 2", Kind::Toggle(false))
                        .size(Size::Large)
                        .icon(Icon::Swatch(Color::rgb(0xFF, 0xFF, 0xFF)))
                        .tip("2"),
                    b(SWATCHES, "Colors", Kind::Swatches { colors, cols: 6 }),
                    b(EDIT_COLORS, "Edit colors", Kind::Button)
                        .size(Size::Large)
                        .icon(square(32, s))
                        .tip("EC"),
                ],
            },
        ],
    };
    let view = Tab {
        label: "View".into(),
        tip: "V".into(),
        groups: vec![
            Group {
                label: "Zoom".into(),
                icon: swatch(0x90),
                tip: "ZZ".into(),
                commands: vec![
                    b(ZOOM_IN, "Zoom in", Kind::Button)
                        .size(Size::Large)
                        .icon(square(32, s))
                        .tip("I"),
                ],
            },
            Group {
                label: "Show or hide".into(),
                icon: swatch(0xA0),
                tip: "ZH".into(),
                commands: vec![
                    b(STATUS, "Status bar", Kind::Check(true)).tip("S"),
                    b(TEXT_BAR, "Text toolbar", Kind::Check(false)).enabled(false).tip("T"),
                ],
            },
        ],
    };
    let mut rb =
        Ribbon::new("File", vec![MenuItem::item("New"), MenuItem::item("Open")], vec![home, view]);
    rb.app_tip = "F".into();
    rb.quick = vec![
        b(SAVE, "Save", Kind::Button).icon(square(16, s)).tip("1"),
        b(UNDO, "Undo", Kind::Button).icon(square(16, s)).tip("2").enabled(false),
    ];
    rb
}

const WIDE: i32 = 760;
const NARROW: i32 = 320;
/// Too narrow for the sample's groups even all folded.
const CRAMPED: i32 = 160;

struct Bench {
    theme: Theme,
    text: TextRenderer,
}

impl Bench {
    fn new(theme: Theme) -> Bench {
        let text = TextRenderer::load(&theme.fonts);
        Bench { theme, text }
    }

    fn plain() -> Bench {
        Bench { theme: Theme::default(), text: TextRenderer::load(&FontConfig::default()) }
    }

    fn cx(&self) -> MenuCtx<'_> {
        MenuCtx { text: &self.text, theme: &self.theme, within: Rect::new(0, 0, 2000, 2000) }
    }

    fn lay(&self, rb: &Ribbon, w: i32) -> Layout {
        let cm = self.theme.controls();
        let r = Rect::new(0, 0, w, 0);
        layout(rb, r, &self.text, self.theme.fonts.size_px, &cm)
    }
}

fn click(x: i32, y: i32, time: u32) -> Click {
    Click { x, y, time, double_ms: 500 }
}

fn mid(r: Rect) -> (i32, i32) {
    (r.x + r.width / 2, r.y + r.height / 2)
}

fn press_at(rb: &mut Ribbon, b: &Bench, l: &Layout, r: Rect) -> Action {
    let (x, y) = mid(r);
    rb.press(l, x, y, false, click(x, y, 0), &b.cx())
}

fn tap(rb: &mut Ribbon, b: &Bench, l: &Layout, r: Rect) -> Action {
    press_at(rb, b, l, r);
    let (x, y) = mid(r);
    rb.release(l, x, y)
}

fn keys(rb: &mut Ribbon, b: &Bench, l: &Layout, ks: &[Key]) -> Action {
    let mut last = Action::None;
    for &k in ks {
        last = rb.key(l, k, &b.cx());
    }
    last
}

fn cmd(group: usize, command: usize) -> Target {
    Target::command(group, command)
}

#[test]
fn key_tips_walk_from_the_tabs_to_a_command_and_escape_steps_back() {
    let b = Bench::plain();
    let mut rb = sample(1);
    let l = b.lay(&rb, WIDE);
    assert_eq!(rb.alt(), Action::Redraw);
    assert_eq!(rb.tips, Tips::Top);
    let top: Vec<Target> = rb.badges(&l).into_iter().map(|b| b.0).collect();
    assert_eq!(
        top,
        [Target::App, Target::Quick(0), Target::Quick(1), Target::Tab(0), Target::Tab(1)]
    );
    assert_eq!(keys(&mut rb, &b, &l, &[Key::Char('h')]), Action::Redraw);
    assert_eq!(rb.tips, Tips::Tab);
    assert_eq!(keys(&mut rb, &b, &l, &[Key::Char('x')]), Action::Run(CUT));
    assert_eq!(rb.tips, Tips::Off);
    rb.alt();
    keys(&mut rb, &b, &l, &[Key::Char('v')]);
    assert_eq!((rb.current, rb.tips), (1, Tips::Tab), "V at the top is View, not Paste");
    let l = b.lay(&rb, WIDE);
    keys(&mut rb, &b, &l, &[Key::Escape]);
    assert_eq!(rb.tips, Tips::Top);
    keys(&mut rb, &b, &l, &[Key::Escape]);
    assert_eq!(rb.tips, Tips::Off);
    assert!(!rb.active());
}

#[test]
fn a_two_letter_tip_narrows_the_badges_then_opens_its_menu() {
    let b = Bench::plain();
    let mut rb = sample(1);
    let l = b.lay(&rb, WIDE);
    rb.alt();
    keys(&mut rb, &b, &l, &[Key::Char('h'), Key::Char('s')]);
    assert_eq!(rb.typed, "S");
    let shown: Vec<&str> =
        (rb.badges(&l).into_iter()).filter(|(_, t)| rb.badge_shown(t)).map(|(_, t)| t).collect();
    assert_eq!(shown, ["SZ"]);
    // The capital of the sharp s is two letters.
    for c in ['q', 'ß'] {
        keys(&mut rb, &b, &l, &[Key::Char(c)]);
        assert_eq!(rb.typed, "S", "{c}: a letter no tip continues is dropped");
    }
    keys(&mut rb, &b, &l, &[Key::Char('z')]);
    assert!(rb.menu_open(), "Size opens its menu");
    assert_eq!(rb.pressed, Some(cmd(2, 0)));
    assert_eq!(keys(&mut rb, &b, &l, &[Key::Down, Key::Enter]), Action::Pick(SIZE, 1));
    assert!(!rb.menu_open());
    rb.alt();
    keys(&mut rb, &b, &l, &[Key::Char('h'), Key::Char('s')]);
    rb.toggle_minimized(&l);
    rb.alt();
    assert!(rb.badges(&l).iter().all(|(_, t)| rb.badge_shown(t)), "{:?} is left", rb.typed);
}

#[test]
fn a_greyed_command_shows_a_tip_that_presses_nothing() {
    let b = Bench::plain();
    let mut rb = sample(1);
    rb.current = 1;
    let l = b.lay(&rb, WIDE);
    rb.alt();
    keys(&mut rb, &b, &l, &[Key::Char('v')]);
    assert!(rb.badges(&l).iter().any(|(_, t)| *t == "T"));
    assert_eq!(keys(&mut rb, &b, &l, &[Key::Char('t')]), Action::Redraw);
    assert_eq!(keys(&mut rb, &b, &l, &[Key::Char('s')]), Action::Run(STATUS));
}

#[test]
fn a_narrow_ribbon_folds_its_groups_from_the_right() {
    let b = Bench::plain();
    let rb = sample(1);
    let wide = b.lay(&rb, 2000);
    assert!(wide.groups.iter().all(|g| !g.folded));
    let mut last = usize::MAX;
    for w in (200..2000).step_by(40) {
        let l = b.lay(&rb, w);
        let folded: Vec<bool> = l.groups.iter().map(|g| g.folded).collect();
        let n = folded.iter().filter(|&&f| f).count();
        assert!(folded.iter().skip_while(|f| !**f).all(|f| *f), "{w}: a suffix folds");
        if l.panel.is_none() {
            assert!(l.groups.is_empty() && l.bounds.height < wide.bounds.height);
            assert!(w < NARROW, "{w}: only a cramped ribbon drops its panel");
            continue;
        }
        assert!(n <= last, "{w}: a wider ribbon folds no more");
        last = n;
        let right = l.groups.last().unwrap().bounds.right();
        assert!(right <= w, "{w}: the groups fit, folded or not");
        assert_eq!(l.bounds.height, wide.bounds.height);
    }
    let l = b.lay(&rb, NARROW);
    assert!(l.groups[3].folded && !l.groups[0].folded);
}

#[test]
fn a_folded_group_opens_its_drawer_under_it_and_a_command_there_runs_and_closes_it() {
    let b = Bench::plain();
    let mut rb = sample(1);
    let l = b.lay(&rb, NARROW);
    let g = l.groups.iter().position(|g| g.folded).unwrap();
    let bounds = l.groups[g].bounds;
    assert_eq!(press_at(&mut rb, &b, &l, bounds), Action::Redraw);
    let d = rb.drawer.clone().expect("the drawer opens");
    assert_eq!(d.anchor, crate::controls::hosted::Anchor::Below(bounds));
    assert_eq!(rb.spots().len(), 1);
    assert_eq!(rb.pressed, Some(Target::Group(g)));
    let gl = d.group_at(g).unwrap();
    assert!(!gl.folded && !gl.slots.is_empty());
    let commands = &rb.tabs[0].groups[g].commands;
    let first = commands
        .iter()
        .position(|c| c.enabled && !matches!(c.kind, Kind::Swatches { .. }))
        .unwrap();
    let id = commands[first].id;
    let t = cmd(g, first);
    assert_eq!(rb.target_rect(&l, t), Some(gl.slots[first].main));
    let got = tap(&mut rb, &b, &l, gl.slots[first].main);
    assert_eq!(got, Action::Run(id));
    assert!(rb.drawer.is_none());
}

#[test]
fn a_ribbon_too_narrow_for_one_tab_shows_no_panel_on_any_and_does_not_minimize() {
    let b = Bench::plain();
    let cm = b.theme.controls();
    let mut rb = sample(1);
    let view_fits = layout::groups(&rb.tabs[1], CRAMPED, &b.text, b.theme.fonts.size_px, &cm);
    assert!(view_fits.is_some(), "View alone fits folded");
    let home = b.lay(&rb, CRAMPED);
    assert!(home.panel.is_none() && !home.fits);
    let (x, y) = mid(home.tabs[1]);
    rb.press(&home, x, y, false, click(x, y, 1000), &b.cx());
    assert_eq!(rb.current, 1);
    assert!(rb.drawer.is_some(), "View opens its drawer");
    let view = b.lay(&rb, CRAMPED);
    assert_eq!(view.bounds, home.bounds, "the height stays");
    assert!(view.panel.is_none() && view.groups.is_empty());
    assert_ne!(rb.press(&view, x, y, false, click(x, y, 1100), &b.cx()), Action::Relaid);
    assert!(!rb.minimized, "a double click leaves it");
    assert_eq!(rb.toggle_minimized(&view), Action::None);
    assert!(!rb.minimized);
}

#[test]
fn a_double_click_on_a_tab_minimizes_and_a_tab_then_opens_a_drawer() {
    let b = Bench::plain();
    let mut rb = sample(1);
    let cm = b.theme.controls();
    let l = b.lay(&rb, WIDE);
    let full = l.bounds.height;
    let (x, y) = mid(l.tabs[1]);
    assert_eq!(rb.press(&l, x, y, false, click(x, y, 100), &b.cx()), Action::Redraw);
    assert_eq!(rb.press(&l, x, y, false, click(x, y, 200), &b.cx()), Action::Relaid);
    assert!(rb.minimized && rb.current == 1);
    let l = b.lay(&rb, WIDE);
    assert!(l.panel.is_none() && l.groups.is_empty());
    assert_eq!(l.bounds.height, full - layout::panel_h(&cm));
    let (x, y) = mid(l.tabs[0]);
    rb.press(&l, x, y, false, click(x, y, 5000), &b.cx());
    let d = rb.drawer.clone().expect("the tab's drawer");
    assert_eq!((rb.current, d.group), (0, None));
    assert_eq!(d.anchor, crate::controls::hosted::Anchor::Below(l.tab_row));
    assert_eq!(d.groups.len(), 4);
    assert_eq!(rb.toggle_minimized(&l), Action::Relaid);
    assert!(!rb.minimized && rb.drawer.is_none());
}

#[test]
fn a_double_click_on_a_tab_restores_a_minimized_ribbon_with_its_drawer_open() {
    let b = Bench::plain();
    let mut rb = sample(1);
    rb.minimized = true;
    let l = b.lay(&rb, WIDE);
    let (x, y) = mid(l.tabs[0]);
    rb.press(&l, x, y, false, click(x, y, 1000), &b.cx());
    assert!(rb.drawer.is_some());
    assert_eq!(rb.press(&l, x, y, false, click(x, y, 1100), &b.cx()), Action::Relaid);
    assert!(!rb.minimized && rb.drawer.is_none());
}

#[test]
fn a_press_on_another_part_acts_on_it_while_a_drawer_or_menu_is_open() {
    let b = Bench::plain();
    let mut rb = sample(1);
    rb.minimized = true;
    let l = b.lay(&rb, WIDE);
    press_at(&mut rb, &b, &l, l.tabs[0]);
    let (x, y) = mid(l.tabs[1]);
    rb.press(&l, x, y, false, click(x, y, 9000), &b.cx());
    let d = rb.drawer.clone().expect("the other tab's drawer opens at once");
    assert_eq!((rb.current, d.group), (1, None));

    let mut rb = sample(1);
    let l = b.lay(&rb, WIDE);
    let (g, i) = (rb.tabs[0].groups.iter().enumerate())
        .find_map(|(g, gr)| {
            let i = gr.commands.iter().position(|c| matches!(c.kind, Kind::Menu(_)))?;
            Some((g, i))
        })
        .expect("a menu command");
    let r = rb.target_rect(&l, cmd(g, i)).unwrap();
    press_at(&mut rb, &b, &l, r);
    assert!(rb.menu_open());
    press_at(&mut rb, &b, &l, l.app);
    let from = rb.menu.as_ref().map(|m| m.from);
    assert_eq!(from, Some(Target::App));
    press_at(&mut rb, &b, &l, l.app);
    assert!(!rb.menu_open(), "a press on the menu's own button closes it");
}

#[test]
fn a_minimized_tab_s_drawer_lays_every_group_unfolded() {
    let b = Bench::plain();
    for (w, minimized) in [(NARROW, true), (CRAMPED, false)] {
        let mut rb = sample(1);
        rb.minimized = minimized;
        let l = b.lay(&rb, w);
        assert!(l.panel.is_none(), "{w}: no panel");
        press_at(&mut rb, &b, &l, l.tabs[0]);
        let d = rb.drawer.clone().expect("the tab's drawer");
        assert_eq!(d.groups.len(), rb.tabs[0].groups.len());
        assert!(d.groups.iter().all(|(_, g)| !g.folded), "{w}: nothing folds");
        let right = d.groups.last().unwrap().1.bounds.right();
        assert!(d.rect.width > right, "{w}: the drawer holds its groups");
    }
}

#[test]
fn a_drawer_wider_than_the_screen_scrolls_with_the_wheel_and_to_the_focus() {
    let b = Bench::plain();
    let screen = Rect::new(0, 0, CRAMPED, 480);
    let cx = MenuCtx { within: screen, ..b.cx() };
    let mut rb = sample(1);
    let l = b.lay(&rb, CRAMPED);
    let (x, y) = mid(l.tabs[0]);
    rb.press(&l, x, y, false, click(x, y, 1000), &cx);
    let d = rb.drawer.clone().expect("the tab's drawer");
    assert_eq!(d.rect.width, CRAMPED);
    let (x, y) = mid(d.rect);
    let ends = |rb: &Ribbon| {
        let of = |g: usize| rb.drawer.as_ref().unwrap().group_at(g).unwrap().bounds;
        (of(0).x, of(d.groups.len() - 1).right())
    };
    let margin = ends(&rb).0;
    assert!(ends(&rb).1 > CRAMPED, "the last group starts off the screen");
    assert!(!rb.wheel(x, y, -3) && !rb.wheel(x, d.rect.bottom(), 3));
    while rb.wheel(x, y, 3) {}
    assert_eq!(ends(&rb).1, CRAMPED - margin, "the wheel ends at the last group");
    let last = mid(rb.target_rect(&l, cmd(3, 3)).unwrap());
    assert_eq!(rb.hit(&l, last.0, last.1), Some(cmd(3, 3)));
    while rb.wheel(x, y, -3) {}
    assert_eq!(ends(&rb).0, margin);

    let whole = |rb: &Ribbon| {
        let r = rb.target_rect(&l, rb.focus.unwrap()).unwrap();
        r.x >= d.rect.x && r.right() <= d.rect.right()
    };
    let stops = rb.stops(&l);
    rb.focus = Some(stops[0]);
    for (k, t) in [(Key::Prev, stops[stops.len() - 1]), (Key::Next, stops[0])] {
        rb.key(&l, k, &cx);
        assert_eq!(rb.focus, Some(t));
        assert!(whole(&rb), "{k:?}");
    }
}

#[test]
fn hit_maps_each_part_back_and_skips_a_greyed_command() {
    let b = Bench::plain();
    let mut rb = sample(1);
    let l = b.lay(&rb, WIDE);
    let hit = |rb: &Ribbon, l: &Layout, r: Rect| rb.hit(l, mid(r).0, mid(r).1);
    assert_eq!(hit(&rb, &l, l.app), Some(Target::App));
    assert_eq!(hit(&rb, &l, l.quick[0]), Some(Target::Quick(0)));
    assert_eq!(hit(&rb, &l, l.quick[1]), None, "Undo is greyed");
    for (i, r) in l.tabs.iter().enumerate() {
        assert_eq!(rb.hit(&l, r.x, r.y), Some(Target::Tab(i)));
    }
    for (g, gl) in l.groups.iter().enumerate() {
        for (i, slot) in gl.slots.iter().enumerate() {
            let piece = |piece| Target::Command { group: g, command: i, piece };
            for (k, r) in slot.swatches.iter().enumerate() {
                assert_eq!(rb.hit(&l, r.x, r.y), Some(piece(Piece::Swatch(k))));
            }
            if slot.swatches.is_empty() {
                assert_eq!(hit(&rb, &l, slot.main), Some(piece(Piece::Main)), "{g} {i}");
            }
            if let Some(d) = slot.drop {
                assert_eq!(rb.hit(&l, d.x, d.bottom() - 1), Some(piece(Piece::Drop)));
            }
        }
    }
    rb.current = 1;
    let l = b.lay(&rb, WIDE);
    assert_eq!(hit(&rb, &l, l.groups[1].slots[1].main), None, "Text toolbar is greyed");
}

#[test]
fn a_button_runs_on_its_release_over_it_and_a_split_arrow_opens_its_menu() {
    let b = Bench::plain();
    let mut rb = sample(1);
    let l = b.lay(&rb, WIDE);
    let cut = l.groups[0].slots[1].main;
    assert_eq!(press_at(&mut rb, &b, &l, cut), Action::Redraw);
    assert_eq!(rb.pressed, Some(cmd(0, 1)));
    assert_eq!(rb.release(&l, 1, 1), Action::Redraw, "let go off it");
    assert_eq!(rb.pressed, None);
    assert_eq!(tap(&mut rb, &b, &l, cut), Action::Run(CUT));
    assert_eq!(tap(&mut rb, &b, &l, l.groups[0].slots[0].main), Action::Run(PASTE));
    assert_eq!(tap(&mut rb, &b, &l, l.groups[1].slots[1].main), Action::Run(FILL));
    let drop = l.groups[0].slots[0].drop.unwrap();
    press_at(&mut rb, &b, &l, drop);
    assert_eq!(rb.menu_rows().map(|r| r.len()), Some(1));
    let spot = rb.spots()[0];
    assert_eq!(spot.anchor, crate::controls::hosted::Anchor::Below(drop));
    let (x, y) = (spot.rect.x + 10, spot.rect.y + spot.rect.height / 2);
    assert_eq!(rb.press(&l, x, y, false, click(x, y, 0), &b.cx()), Action::Pick(PASTE, 0));
    let (x, y) = mid(l.groups[3].slots[2].swatches[4]);
    assert_eq!(
        rb.press(&l, x, y, true, click(x, y, 0), &b.cx()),
        Action::Swatch { id: SWATCHES, index: 4, secondary: true }
    );
    press_at(&mut rb, &b, &l, l.app);
    assert_eq!(rb.menu_rows().map(|r| r.len()), Some(2));
    assert_eq!(rb.press(&l, 2000, 2000, false, click(0, 0, 0), &b.cx()), Action::Redraw);
    assert!(!rb.menu_open());
}

#[test]
fn arrows_and_tab_walk_the_buttons_and_enter_presses_one() {
    let b = Bench::plain();
    let mut rb = sample(1);
    let l = b.lay(&rb, WIDE);
    rb.alt();
    keys(&mut rb, &b, &l, &[Key::Right]);
    assert_eq!((rb.focus, rb.tips), (Some(Target::Tab(0)), Tips::Off));
    keys(&mut rb, &b, &l, &[Key::Down]);
    assert_eq!(rb.focus, Some(cmd(0, 0)));
    keys(&mut rb, &b, &l, &[Key::Next, Key::Next]);
    assert_eq!(rb.focus, Some(cmd(0, 2)));
    keys(&mut rb, &b, &l, &[Key::Prev]);
    assert_eq!(rb.focus, Some(cmd(0, 1)));
    assert_eq!(keys(&mut rb, &b, &l, &[Key::Enter]), Action::Run(CUT));
    rb.focus = Some(cmd(2, 0));
    assert_eq!(keys(&mut rb, &b, &l, &[Key::Enter, Key::Enter]), Action::Pick(SIZE, 0));
    assert!(!rb.active(), "a row of a menu lets the keyboard go, as a button does");
    rb.focus = Some(cmd(0, 0));
    keys(&mut rb, &b, &l, &[Key::Down]);
    assert!(rb.menu_open(), "Down opens the split command's menu");
    keys(&mut rb, &b, &l, &[Key::Escape]);
    assert_eq!(
        rb.focus,
        Some(Target::Command { group: 0, command: 0, piece: Piece::Drop }),
        "the focus comes back from the menu to its arrow"
    );
    rb.focus = Some(cmd(0, 0));
    keys(&mut rb, &b, &l, &[Key::Up]);
    assert_eq!(rb.focus, Some(Target::Tab(0)));
    keys(&mut rb, &b, &l, &[Key::Right, Key::Enter]);
    assert_eq!(rb.current, 1);
    keys(&mut rb, &b, &l, &[Key::Escape]);
    assert!(!rb.active());
}

#[test]
fn escape_from_a_menu_a_press_opened_leaves_the_ribbon_without_the_keyboard() {
    let b = Bench::plain();
    let mut rb = sample(1);
    let l = b.lay(&rb, WIDE);
    let size = rb.target_rect(&l, cmd(2, 0)).unwrap();
    press_at(&mut rb, &b, &l, size);
    assert!(rb.menu_open());
    keys(&mut rb, &b, &l, &[Key::Down, Key::Escape]);
    assert!(!rb.active(), "{:?}", rb.focus);
}

#[test]
fn access_names_each_part_by_its_role_and_state() {
    let b = Bench::plain();
    let mut rb = sample(1);
    let l = b.lay(&rb, WIDE);
    rb.focus = Some(cmd(1, 0));
    let mut tree = Tree::new(crate::access::node(Role::Window, l.bounds));
    let focus = access(&rb, &l, &mut tree, crate::access::ROOT);
    let node = |role, name: &str| {
        let id = tree.find(role, name).unwrap_or_else(|| panic!("{role:?} {name}"));
        tree.get(id).unwrap().clone()
    };
    assert_eq!(Some(focus), tree.find(Role::Button, "Pencil"));
    assert_eq!(node(Role::Tab, "Home").is_selected(), Some(true));
    assert_eq!(node(Role::Tab, "View").is_selected(), Some(false));
    assert_eq!(node(Role::Button, "Pencil").toggled(), Some(Toggled::True));
    assert_eq!(node(Role::Button, "Fill").toggled(), Some(Toggled::False));
    assert_eq!(node(Role::Button, "Cut").access_key(), Some("X"));
    assert!(node(Role::Button, "File").has_popup().is_some());
    assert!(node(Role::Button, "Size").has_popup().is_some());
    assert!(node(Role::Button, "Paste options").has_popup().is_some());
    assert!(tree.find(Role::Group, "Clipboard").is_some());
    assert!(tree.find(Role::Button, "Colour 4").is_some());
    assert!(tree.find(Role::Toolbar, "Quick Access Toolbar").is_some());
    assert!(tree.find(Role::TabPanel, "Home").is_some());
    assert_eq!(node(Role::Button, "Size").toggled(), None);
    let size = (rb.tabs[0].groups.iter_mut())
        .flat_map(|g| &mut g.commands)
        .find(|c| c.label == "Size")
        .unwrap();
    size.latched = true;
    let mut tree = Tree::new(crate::access::node(Role::Window, l.bounds));
    access(&rb, &l, &mut tree, crate::access::ROOT);
    let id = tree.find(Role::Button, "Size").unwrap();
    assert_eq!(tree.get(id).unwrap().toggled(), Some(Toggled::True));
    rb.current = 1;
    let l = b.lay(&rb, WIDE);
    let mut tree = Tree::new(crate::access::node(Role::Window, l.bounds));
    access(&rb, &l, &mut tree, crate::access::ROOT);
    let id = tree.find(Role::CheckBox, "Status bar").unwrap();
    assert_eq!(tree.get(id).unwrap().toggled(), Some(Toggled::True));
    rb.current = 0;
    let l = b.lay(&rb, NARROW);
    let mut tree = Tree::new(crate::access::node(Role::Window, l.bounds));
    access(&rb, &l, &mut tree, crate::access::ROOT);
    let folded = l.groups.iter().position(|g| g.folded).unwrap();
    let name = &rb.tabs[0].groups[folded].label;
    assert!(tree.find(Role::Button, name).is_some(), "{name}");
}

fn looks() -> Vec<(&'static str, Theme)> {
    let dark = crate::glass::in_mode(crate::glass::Mode::Dark);
    vec![
        ("classic", Theme::default()),
        ("glass", theme_for(Interface::Glass)),
        ("glass dark", crate::interfaces::glass(&dark)),
    ]
}

fn render(base: &Theme, rb: &Ribbon, w: i32, s: i32) -> Canvas {
    let b = Bench::new(base.clone());
    let l = b.lay(rb, w);
    let mut h = l.bounds.bottom();
    h = h.max(rb.drawer.as_ref().map_or(0, |d| d.rect.bottom()));
    h = h.max(rb.spots().iter().map(|sp| sp.rect.bottom()).max().unwrap_or(0));
    let mut cw = w.max(rb.drawer.as_ref().map_or(0, |d| d.rect.right()));
    cw = cw.max(rb.spots().iter().map(|sp| sp.rect.right()).max().unwrap_or(0));
    let theme = base.scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let mut c = Canvas::new((cw * s) as u32, (h * s) as u32);
    c.fill_rect(c.bounds(), Color::rgb(0x80, 0x80, 0x80));
    draw(&mut c, &text, &theme.paint(), rb, &l, theme.fonts.size_px);
    rb.draw_popups(&mut c, &theme, &text);
    c
}

type Shown = (&'static str, Ribbon, i32);

/// The states the pins hold, each with the width it lays out at.
fn states(base: &Theme, s: i32) -> Vec<Shown> {
    let b = Bench::new(base.clone());
    let with = |name, w: i32, f: &dyn Fn(&mut Ribbon, &Layout)| -> Shown {
        let mut rb = sample(s);
        let l = b.lay(&rb, w);
        f(&mut rb, &l);
        (name, rb, w)
    };
    vec![
        with("rest", WIDE, &|_, _| {}),
        with("hot", WIDE, &|rb, _| rb.hot = Some(cmd(0, 1))),
        with("pressed", WIDE, &|rb, _| rb.pressed = Some(cmd(1, 2))),
        with("hot latched", WIDE, &|rb, _| rb.hot = Some(cmd(1, 0))),
        with("hot tab", WIDE, &|rb, _| rb.hot = Some(Target::Tab(1))),
        with("selected tab", WIDE, &|rb, _| rb.current = 1),
        with("folded", NARROW, &|_, _| {}),
        with("folded open", NARROW, &|rb, l| {
            let g = l.groups.iter().position(|g| g.folded).unwrap();
            press_at(rb, &b, l, l.groups[g].bounds);
        }),
        with("tips top", WIDE, &|rb, _| {
            rb.alt();
        }),
        with("tips tab", WIDE, &|rb, l| {
            rb.alt();
            keys(rb, &b, l, &[Key::Char('h')]);
        }),
        with("minimized", WIDE, &|rb, _| rb.minimized = true),
        with("minimized drawer", WIDE, &|rb, _| {
            rb.minimized = true;
            let l = b.lay(rb, WIDE);
            press_at(rb, &b, &l, l.tabs[1]);
        }),
        with("app menu", WIDE, &|rb, l| {
            press_at(rb, &b, l, l.app);
        }),
        with("cramped", CRAMPED, &|_, _| {}),
        with("cramped drawer", CRAMPED, &|rb, l| {
            press_at(rb, &b, l, l.tabs[0]);
        }),
    ]
}

#[test]
fn each_state_is_pinned_in_every_look_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    let mut looks = looks();
    looks.push(("glass 150%", theme_for(Interface::Glass).with_form_text(150)));
    for (name, base) in looks {
        for s in [1, 2] {
            for (state, rb, w) in states(&base, s) {
                let h = fnv(&render(&base, &rb, w, s));
                got.push((format!("{name} {s} {state}"), h));
            }
        }
    }
    let grown = render(&Theme::default().with_form_text(200), &sample(1), 2 * WIDE, 1);
    got.push(("classic 200% 1 rest".into(), fnv(&grown)));
    crate::pins::check("controls/ribbon", &got);
}

fn cell(c: &Canvas, r: Rect) -> Vec<u32> {
    (r.y..r.bottom())
        .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
        .map(|(x, y)| c.get(x, y))
        .collect()
}

#[test]
fn a_lit_command_the_latched_tool_and_the_open_tab_draw_apart_from_rest() {
    crate::pins::fonts();
    for (name, base) in looks() {
        let b = Bench::new(base.clone());
        let rest = sample(1);
        let l = b.lay(&rest, WIDE);
        let at_rest = render(&base, &rest, WIDE, 1);
        let cut = l.groups[0].slots[1].main;
        let mut hot = sample(1);
        hot.hot = Some(cmd(0, 1));
        let lit = render(&base, &hot, WIDE, 1);
        assert_ne!(cell(&lit, cut), cell(&at_rest, cut), "{name}: hot Cut");
        let (pencil, fill) = (l.groups[1].slots[0].main, l.groups[1].slots[1].main);
        assert_ne!(cell(&at_rest, pencil), cell(&at_rest, fill), "{name}: the latched tool");
        let strip = |r: Rect| Rect::new(r.x + 4, r.y, 4, 1);
        assert_ne!(
            cell(&at_rest, strip(l.tabs[0])),
            cell(&at_rest, strip(l.tabs[1])),
            "{name}: the open tab"
        );
    }
}

#[test]
fn a_dark_symbolic_picture_takes_the_label_ink_on_a_dark_ribbon() {
    use crate::icon::testing::{dark_glyph, drawn_contrast};
    crate::pins::fonts();
    let hcb = Theme {
        colors: crate::schemes::scheme("High Contrast Black").unwrap(),
        ..Theme::default()
    };
    let grounds = [("glass dark", looks().swap_remove(2).1), ("hc black", hcb)];
    let mut got = Vec::new();
    for (name, base) in grounds {
        for s in [1, 2] {
            for (which, at, side, enabled) in
                [("large", 0, 32, true), ("small", 1, 16, true), ("greyed", 2, 16, false)]
            {
                let with = |pic: Canvas| {
                    let mut rb = sample(s);
                    let cmd = &mut rb.tabs[0].groups[0].commands[at];
                    cmd.icon = Icon::Picture(pic);
                    cmd.enabled = enabled;
                    render(&base, &rb, WIDE, s)
                };
                let px = (side * s) as u32;
                let before = with(Canvas::new(px, px));
                let after = with(dark_glyph(side * s, 1));
                let k = drawn_contrast(&before, &after);
                let want = if enabled { 3.0 } else { 1.5 };
                assert!(k >= want, "{name} {which} @{s}: reads at {k:.2}:1");
                got.push((format!("{name} {which} {s}"), fnv(&after)));
            }
        }
    }
    crate::pins::check("controls/ribbon_dark_picture", &got);
}
