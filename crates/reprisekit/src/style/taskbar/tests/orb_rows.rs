use super::*;
use crate::glass;
use crate::interfaces::{small_bar, theme_with};
use crate::paint::Look;
use crate::style::taskbar::start::draw_orb;
use crate::taskbar::{Bands, BarSpan, ClockText};
use crate::theme::Theme;

/// Glass and Onyx, each also with small icons.
fn orb_bars() -> Vec<(&'static str, Theme)> {
    let onyx = glass::Settings {
        style: glass::Style::Onyx,
        ..glass::Settings::default()
    };
    [("glass", glass::Settings::default()), ("onyx", onyx)]
        .into_iter()
        .flat_map(|(name, g)| {
            let full = theme_with(Interface::Glass, Default::default(), false, &g);
            let mut small = full.clone();
            small_bar(&mut small, &g);
            [
                (name, full),
                (
                    if name == "glass" {
                        "glass-small"
                    } else {
                        "onyx-small"
                    },
                    small,
                ),
            ]
        })
        .collect()
}

/// `theme`'s orb in `state` alone on a clear bottom bar `rows` rows deep at scale `s`, and the
/// bar's layout.
fn orb_in(theme: &Theme, rows: i32, s: i32, state: &TaskbarState) -> (Canvas, TaskbarLayout) {
    let span = BarSpan {
        edge: Edge::Bottom,
        length: 300,
        thickness: rows * theme.metrics.taskbar_height,
    };
    let clock = ClockText { time: 30, date: 30 };
    let shape = theme.taskbar_shape();
    let c = TaskbarCounts::default();
    let l = TaskbarLayout::compute_on(
        &theme.metrics,
        &shape,
        span,
        true,
        c,
        clock,
        Bands::default(),
    )
    .scaled(s);
    let theme = theme.scaled(s);
    let Look::Styled(st) = &theme.look else {
        panic!("a styled bar")
    };
    let mut canvas = Canvas::new(l.width as u32, l.height as u32);
    draw_orb(&mut canvas, st, &l, state, 0, 0, s);
    (canvas, l)
}

fn orb_alone(theme: &Theme, rows: i32, s: i32) -> (Canvas, TaskbarLayout) {
    orb_in(theme, rows, s, &TaskbarState::default())
}

#[test]
fn a_bar_of_rows_holds_the_whole_round_disc_centred_down_it_with_the_mark_on_it() {
    let alpha = |c: &Canvas, x: i32, y: i32| c.get(x, y) >> 24;
    // Over the shade Onyx's disc casts and under Glass's lip and rim.
    let on_disc = |a: u32| a > 112;
    for (name, theme) in orb_bars() {
        for s in [1, 2] {
            for rows in [2, 3] {
                let at = format!("{name} {rows} rows at {s}");
                let (c, l) = orb_alone(&theme, rows, s);
                let disc = l.start_disc.expect("the disc");
                let cx = disc.x + disc.width / 2;
                let down: Vec<i32> = (0..l.height)
                    .filter(|&y| on_disc(alpha(&c, cx, y)))
                    .collect();
                let (top, foot) = (down[0], *down.last().unwrap());
                assert!(
                    (top - (l.height - 1 - foot)).abs() <= s,
                    "{at}: the disc {top}..={foot} is centred down the {} px bar",
                    l.height
                );
                assert!(
                    (foot - top + 1 - disc.height).abs() <= 2 * s,
                    "{at}: the whole disc, {} px, not {top}..={foot}",
                    disc.height
                );
                for y in [top, foot] {
                    let run = (0..l.width).filter(|&x| on_disc(alpha(&c, x, y))).count() as i32;
                    assert!(
                        run * 3 < disc.width,
                        "{at}: row {y} is a cap {run} px wide, no flat chord"
                    );
                }
                if s == 2 {
                    let inked = |y: i32| (0..l.width).any(|x| alpha(&c, x, y) > 0);
                    let first = (0..l.height).find(|&y| inked(y)).expect("ink");
                    let mut seen: Vec<u32> = (0..l.width)
                        .map(|x| alpha(&c, x, first))
                        .filter(|&a| a > 0)
                        .collect();
                    seen.sort();
                    seen.dedup();
                    assert!(seen.len() > 1, "{at}: an anti-aliased curve over the top");
                }
                let i = start_icon_box(st_of(&theme, s).as_ref(), &l, &TaskbarState::default(), s);
                let off = (
                    2 * (i.x - disc.x) + i.width - disc.width,
                    2 * (i.y - disc.y) + i.height - disc.height,
                );
                assert!(
                    off.0.abs() <= 1 && off.1.abs() <= 1,
                    "{at}: the mark {i:?} centred on the disc {disc:?}"
                );
            }
        }
    }
}

fn st_of(theme: &Theme, s: i32) -> Arc<crate::style::Style> {
    match theme.scaled(s).look {
        Look::Styled(st) => st,
        Look::Classic => panic!("a styled bar"),
    }
}

#[test]
fn a_bar_of_rows_pins_its_glass_and_onyx_orb_at_rest_lit_and_held_at_scale_1_and_2() {
    let hot = TaskbarState {
        start_hot: true,
        ..TaskbarState::default()
    };
    let held = TaskbarState {
        start_pressed: true,
        ..TaskbarState::default()
    };
    let mut got = Vec::new();
    for (name, theme) in orb_bars() {
        for s in [1, 2] {
            for rows in [2, 3] {
                let fnv =
                    |state: &TaskbarState| crate::pins::fnv(&orb_in(&theme, rows, s, state).0);
                let (rest, lit, pressed) = (fnv(&TaskbarState::default()), fnv(&hot), fnv(&held));
                let at = format!("{name} {rows} rows {s}");
                assert!(
                    lit != rest && pressed != rest && lit != pressed,
                    "{at}: three looks"
                );
                got.push((format!("{at} hot"), lit));
                got.push((format!("{at} pressed"), pressed));
                got.push((at, rest));
            }
        }
    }
    crate::pins::check("taskbar/rows_orb", &got);
}
