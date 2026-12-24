//! A view scrolls up and down, by steps and by odd px: its last picture moved, with the named rects
//! drawn over it, is the picture drawn whole.

use super::*;
use crate::controls::listview::Group;
use crate::controls::relit_tests::{onyx, themes};
use crate::glass::Settings;
use crate::interface::Interface;
use crate::theme::{TextUnits, Theme};

/// Long enough for a step to keep more than it brings in.
fn view_of(mode: Mode, u: TextUnits) -> Rect {
    match mode {
        Mode::List => Rect::new(10, 8, u.len(800), 118),
        _ => Rect::new(10, 8, 306, 760),
    }
}

/// The sample's entries `times` over, some with ink above and below their row.
fn long(mode: Mode, grouped: bool, times: usize) -> ShellView {
    let mut sv = sample(mode, grouped);
    let six = sv.entries.clone();
    let over = "\u{301}\u{302}\u{303}\u{304}\u{306}\u{307}\u{308}";
    let under = "\u{316}\u{317}\u{318}\u{319}\u{31C}\u{31D}";
    let entries = (0..times * six.len()).map(|i| {
        let mut e = six[i % six.len()].clone();
        e.name = match i % 4 {
            1 => format!("Z{over}g{under} {i}"),
            _ => format!("{i} {}", e.name),
        };
        e
    });
    sv.set_entries(entries.collect());
    if grouped {
        let titled = |first: usize| Group {
            title: format!("From {first} gj"),
            first,
        };
        sv.groups = [0, 1, 9, 20].map(titled).into();
    }
    sv.selection.set = [0, 3, 4, 8, 15, 22].into();
    sv.selection.focus = Some(8);
    sv
}

type Step = (&'static str, fn(&mut ShellView, &Layout));

const STEPS: [Step; 8] = [
    ("three rows", |sv, lay| _ = wheel(sv, 3, lay)),
    ("a row", |sv, lay| _ = scroll(sv, 1, lay)),
    ("odd px", |sv, _| match sv.mode {
        Mode::List => sv.left += 37,
        Mode::Details => sv.top += 2,
        _ => sv.top += 13,
    }),
    ("back, and the pointer on another cell", |sv, lay| {
        wheel(sv, -3, lay);
        sv.hot = Some(9);
    }),
    ("near the end", |sv, lay| {
        sv.top = lay.max_top.saturating_sub(1);
        sv.left = (lay.content.0 - lay.body.width - 5).max(0);
    }),
    ("past the end", |sv, lay| match sv.mode {
        Mode::List => _ = hscroll(sv, 50, lay),
        _ => _ = scroll(sv, 4, lay),
    }),
    ("off the end", |sv, lay| match sv.mode {
        Mode::List => _ = hscroll(sv, -41, lay),
        _ => _ = scroll(sv, -1, lay),
    }),
    ("the start", |sv, _| (sv.top, sv.left) = (0, 0)),
];

fn sweep(look: Interface, settings: &Settings) {
    for (name, theme) in themes(look, settings) {
        let text = TextRenderer::load(&theme.fonts);
        for (mode, grouped) in [
            (Mode::Details, true),
            (Mode::Details, false),
            (Mode::List, true),
            (Mode::List, false),
            (Mode::Icons, true),
            (Mode::Tiles, false),
            (Mode::Thumbnails, true),
        ] {
            let mut moved = Vec::new();
            for scale in [1, 2] {
                let mut sv = long(mode, grouped, 12);
                sv.hot = Some(4);
                let at = format!("{name}, {mode:?}, groups {grouped}, scale {scale}");
                moved = steps(&mut sv, &theme, &text, scale, &at);
            }
            assert!(moved.len() > 3, "{name}, {mode:?}: only {moved:?} moved");
        }
    }
}

/// The steps that moved the picture.
fn steps(
    sv: &mut ShellView,
    theme: &Theme,
    text: &TextRenderer,
    scale: i32,
    at: &str,
) -> Vec<&'static str> {
    let (view, ground) = (view_of(sv.mode, theme.text), theme.colors.button_face);
    let paint = |c: &mut Canvas, sv: &ShellView, lay: &Layout| {
        c.fill_rect(c.bounds(), ground);
        let (p, px) = (theme.paint(), theme.fonts.size_px);
        draw(c, text, &p, sv, lay, sv.bars.lit(), px);
    };
    let whole = |sv: &ShellView, lay: &Layout| {
        let (w, h) = (view.right() + 14, view.bottom() + 10);
        let mut c = Canvas::with_scale(w as u32, h as u32, scale);
        paint(&mut c, sv, lay);
        c
    };
    let lay_of = |sv: &ShellView| layout(sv, view, &theme.controls());
    let mut shown = whole(sv, &lay_of(sv));
    let mut moved = Vec::new();
    for (step, run) in STEPS {
        let lay = lay_of(sv);
        let was = sv.place(&lay);
        run(sv, &lay);
        let lay = lay_of(sv);
        let want = whole(sv, &lay);
        let Some((by, rects)) = sv.scrolled(&lay, &was) else {
            shown = want;
            continue;
        };
        shown.scroll(by);
        for r in rects {
            shown.with_clip(r, |c| {
                c.clear_rect(r);
                paint(c, sv, &lay);
            });
        }
        let off = shown.differing_rect(&want);
        assert!(off.is_empty(), "{at}, {step} by {by:?}: {off:?} is wrong");
        moved.push(step);
    }
    moved
}

#[test]
fn classic_views_scroll_as_they_draw_whole() {
    sweep(Interface::Classic, &Settings::default());
}

#[test]
fn blue_views_scroll_as_they_draw_whole() {
    sweep(Interface::Blue, &Settings::default());
}

#[test]
fn glass_views_scroll_as_they_draw_whole() {
    sweep(Interface::Glass, &Settings::default());
}

#[test]
fn onyx_views_scroll_as_they_draw_whole() {
    sweep(Interface::Glass, &onyx());
}

#[test]
fn a_view_with_something_over_its_cells_draws_whole() {
    let theme = crate::interfaces::theme_for(Interface::Classic);
    let cm = theme.controls();
    type Put = (&'static str, fn(&mut ShellView));
    let over: [Put; 6] = [
        ("nothing", |_| {}),
        ("a rename box", |sv| {
            sv.edit = Some((2, TextEdit::new("a", false)))
        }),
        ("a marquee", |sv| {
            sv.marquee = Some(Rect::new(20, 40, 30, 30))
        }),
        ("a note", |sv| {
            sv.note = Some(Note {
                text: "None".into(),
                ..Default::default()
            })
        }),
        ("a drop target", |sv| sv.drop_target = Some(3)),
        ("a column sideways", |sv| sv.left += 20),
    ];
    let view = view_of(Mode::Details, theme.text);
    for (what, put) in over {
        let mut sv = long(Mode::Details, false, 12);
        sv.left = 0;
        let lay = layout(&sv, view, &cm);
        let was = sv.place(&lay);
        put(&mut sv);
        scroll(&mut sv, 2, &lay);
        let named = sv.scrolled(&layout(&sv, view, &cm), &was);
        assert_eq!(named.is_some(), what == "nothing", "{what}");
    }

    let mut sv = long(Mode::Details, false, 12);
    let lay = layout(&sv, view, &cm);
    let was = sv.place(&lay);
    page(&mut sv, 1, &lay);
    assert_eq!(sv.scrolled(&layout(&sv, view, &cm), &was), None, "a page");
}
