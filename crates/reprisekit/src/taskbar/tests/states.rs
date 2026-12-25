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
                glow: Some(crate::theme::Color::rgb(113, 164, 168)),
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
    let mut got = Vec::new();
    for (name, theme) in every_bar() {
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            // Beside an orb the hidden icons open in a flyout.
            let slides = !theme.taskbar_shape().orb_rise.is_some();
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

#[test]
fn a_styled_bar_pins_each_state() {
    let icons: [(&str, Set); 6] = [
        ("lit", |st| {
            st.start_hot = true;
            st.orb_glow = 100;
            st.quick_hot = Some(0);
            st.pager_hot = Some(0);
            st.task_hot = Some(0);
            st.chevron.hot = true;
            st.show_desktop_hot = true;
        }),
        ("held", |st| {
            st.start_pressed = true;
            st.orb_glow = 100;
            st.quick_pressed = Some(0);
            st.pager[2].attention = true;
            st.task_pressed = Some(0);
            st.chevron = PopupCell { hot: true, held: true, ..PopupCell::default() };
        }),
        ("group lit", |st| {
            st.tasks[1].active = true;
            st.task_hot = Some(3);
            st.chevron.open = true;
        }),
        ("group active", |st| st.tasks[3].active = true),
        ("group active and lit", |st| {
            st.tasks[3].active = true;
            st.tasks[3].glow = None;
            st.task_hot = Some(3);
        }),
        ("group held", |st| {
            st.task_pressed = Some(3);
            st.chevron = PopupCell { hot: true, open: true, held: true, ..PopupCell::default() };
        }),
    ];
    let labels: [(&str, Set); 7] = [
        ("label lit", |st| st.task_hot = Some(1)),
        ("label held", |st| st.task_pressed = Some(1)),
        ("label active", |st| st.tasks[1].active = true),
        ("label active and lit", |st| {
            st.tasks[1].active = true;
            st.task_hot = Some(1);
        }),
        ("label lit after active", |st| {
            st.tasks[0].active = true;
            st.task_hot = Some(1);
        }),
        ("label lit before active", |st| {
            st.tasks[2].active = true;
            st.tasks[1].glow = None;
            st.task_hot = Some(1);
        }),
        ("label held after active", |st| {
            st.tasks[0].active = true;
            st.task_pressed = Some(1);
        }),
    ];
    let icon_row = (&[0, 1, 2, 3][..], TaskRow::Icons);
    let label_row = (&[1, 1, 1][..], TaskRow::AtLeast(62));
    let mixed_row = (&[1, 0, 2, 1][..], TaskRow::AtLeast(62));
    let scenes = [
        (Edge::Bottom, icon_row, &icons[..]),
        (Edge::Left, icon_row, &icons[..]),
        (Edge::Top, icon_row, &icons[..1]),
        (Edge::Right, icon_row, &icons[..1]),
        (Edge::Bottom, label_row, &labels[..]),
        (Edge::Bottom, mixed_row, &[("label lit beside a pin and a group", labels[0].1)][..]),
    ];
    let mut got = Vec::new();
    for (name, theme) in every_bar() {
        if ["classic", "onyx-small"].contains(&name) {
            continue;
        }
        for (edge, row, states) in scenes {
            for s in [1, 2] {
                let draw = |set| crate::pins::fnv(&drawn(&theme, edge, row, s, false, set));
                let rest = draw(|_| ());
                for (state, set) in states {
                    let (what, h) = (format!("{name} {} {state} {s}", edge.name()), draw(*set));
                    assert_ne!(h, rest, "{what} draws as at rest");
                    got.push((what, h));
                }
            }
        }
    }
    crate::pins::check("taskbar/states", &got);
}
