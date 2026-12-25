use super::rows::{clock_for, every_bar};
use super::*;
use crate::raster::Canvas;
use crate::theme::Theme;

type Set = fn(&mut TaskbarState);

/// A flat square, each `n` in its own shade.
pub(super) fn icon(px: i32, n: usize) -> Canvas {
    let shade = 0xFF20_4060 + 0x0030_3030 * n as u32;
    Canvas::from_pixels(px as u32, px as u32, vec![shade; (px * px) as usize])
}

/// A bar with something in every cell, and three icons behind its tray arrow. The rows of an orb
/// that stands past the bar are drawn with it.
fn drawn(
    theme: &Theme,
    edge: Edge,
    (stacks, row): (&[u8], TaskRow),
    s: i32,
    slid: bool,
    set: Set,
) -> Canvas {
    let (m, shape) = (&theme.metrics, theme.taskbar_shape());
    let counts = TaskbarCounts {
        quick: 3,
        pager: 3,
        tasks: stacks.len(),
        tray: 2,
        hidden: 3,
        reveal: if slid { reveal_width(&shape, 3) } else { 0 },
        chevron: true,
        show_desktop: true,
        ..TaskbarCounts::default()
    };
    let (length, thickness) =
        if edge.is_side() { (600, shape.side_default(m)) } else { (900, m.taskbar_height) };
    let span = BarSpan { edge, length, thickness };
    let clock = ClockText { time: 40, date: 60 };
    let mut l = TaskbarLayout::compute_on(m, &shape, span, true, counts, clock, Bands::default());
    l.lay_tasks(m, &shape, stacks, row);
    let (l, theme) = (l.scaled(s), theme.scaled(s));
    let mut st = TaskbarState {
        start_icon: Some(icon(shape.start_icon * s, 4).into()),
        quick_icons: (0..3).map(|k| Some(icon(ICON_SIZE * s, k).into())).collect(),
        pager: vec![PagerButton::default(); 3],
        tasks: (0..stacks.len())
            .map(|k| TaskEntry {
                title: format!("Document {k}"),
                active: false,
                attention: Attention::None,
                icon: Some(icon(shape.task_icon * s, k).into()),
                glow: None,
                keep: 0,
            })
            .collect(),
        tray_icons: (0..l.tray.len()).map(|k| Some(icon(ICON_SIZE * s, k).into())).collect(),
        clock: clock_for(&l),
        ..TaskbarState::default()
    };
    st.pager[1].current = true;
    st.chevron.open = slid;
    set(&mut st);
    let bar = painted(&theme, &l, &st);
    let Some(r) = l.start_orb(st.start_pressed) else { return bar };
    let mut orb = Canvas::new(r.width as u32, r.height as u32);
    crate::look::draw_start_above(&mut orb, &theme, &l, &st);
    let top = (-r.y).max(0);
    let mut c = Canvas::new(bar.width, (top + l.height.max(r.bottom())) as u32);
    c.blit_over(0, top, &bar);
    c.blit_over(r.x, r.y + top, &orb);
    c
}

#[test]
fn a_bar_on_each_edge_pins_with_its_tray_arrow_shut_and_slid_open() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, theme) in every_bar() {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            // Beside an orb the hidden icons open in a flyout.
            let slides = !theme.taskbar_shape().orb;
            for slid in [false, true].into_iter().filter(|slid| slides || !slid) {
                for s in [1, 2] {
                    let row = if edge.is_side() { TaskRow::Shared } else { TaskRow::Icons };
                    let c = drawn(&theme, edge, (&[1, 0, 3], row), s, slid, |_| ());
                    let arrow = if slid { "open" } else { "shut" };
                    let what = format!("{name} {} {arrow} {s}", edge.name());
                    got.push((what, crate::pins::fnv(&c)));
                }
            }
        }
    }
    crate::pins::check("taskbar/edges", &got);
}
