use super::*;
use crate::glass;
use crate::interfaces::{small_bar, theme_with};
use crate::paint::Look;
use crate::style::taskbar::start::draw_orb;
use crate::taskbar::{Bands, BarSpan, ClockText};
use crate::theme::Theme;

fn orb_bars() -> Vec<(&'static str, Theme)> {
    let onyx = glass::Settings { style: glass::Style::Onyx, ..glass::Settings::default() };
    [("glass", glass::Settings::default()), ("onyx", onyx)]
        .into_iter()
        .flat_map(|(name, g)| {
            let full = theme_with(Interface::Glass, Default::default(), false, &g);
            let mut small = full.clone();
            small_bar(&mut small, &g);
            [(name, full), (if name == "glass" { "glass-small" } else { "onyx-small" }, small)]
        })
        .collect()
}

/// The orb alone on a clear bottom bar `rows` rows deep.
fn orb_in(theme: &Theme, rows: i32, s: i32, state: &TaskbarState) -> (Canvas, TaskbarLayout) {
    let span =
        BarSpan { edge: Edge::Bottom, length: 300, thickness: rows * theme.metrics.taskbar_height };
    let clock = ClockText { time: 30, date: 30 };
    let shape = theme.taskbar_shape();
    let c = TaskbarCounts::default();
    let l =
        TaskbarLayout::compute_on(&theme.metrics, &shape, span, true, c, clock, Bands::default())
            .scaled(s);
    let theme = theme.scaled(s);
    let Look::Styled(st) = &theme.look else { panic!("a styled bar") };
    let mut canvas = Canvas::new(l.width as u32, l.height as u32);
    draw_orb(&mut canvas, st, &l, state, 0, 0, s);
    (canvas, l)
}

#[test]
fn a_bar_of_rows_pins_its_glass_and_onyx_orb_at_rest_lit_and_held_at_scale_1_and_2() {
    let hot = TaskbarState { start_hot: true, ..TaskbarState::default() };
    let held = TaskbarState { start_pressed: true, ..TaskbarState::default() };
    let mut got = Vec::new();
    for (name, theme) in orb_bars() {
        for s in [1, 2] {
            for rows in [2, 3] {
                let fnv =
                    |state: &TaskbarState| crate::pins::fnv(&orb_in(&theme, rows, s, state).0);
                let (rest, lit, pressed) = (fnv(&TaskbarState::default()), fnv(&hot), fnv(&held));
                let at = format!("{name} {rows} rows {s}");
                assert!(lit != rest && pressed != rest && lit != pressed, "{at}: three looks");
                got.push((format!("{at} hot"), lit));
                got.push((format!("{at} pressed"), pressed));
                got.push((at, rest));
            }
        }
    }
    crate::pins::check("taskbar/rows_orb", &got);
}
