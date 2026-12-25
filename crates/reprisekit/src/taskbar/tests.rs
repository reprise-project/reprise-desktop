use super::*;
use crate::access::accesskit::{HasPopup, Orientation, Role, Toggled};
use crate::access::{self, Tree};

mod access_tree;
mod buttons;
mod column;
mod edges;
mod narrow;
mod row;
mod rows;
mod states;
mod tray;

fn classic_full(edge: Edge) -> TaskbarLayout {
    let c = TaskbarCounts {
        quick: 2,
        pager: 2,
        tasks: 2,
        tray: 2,
        show_desktop: true,
        chevron: true,
        ..TaskbarCounts::default()
    };
    TaskbarLayout::compute(&Metrics::default(), &TaskbarShape::CLASSIC, 800, false, c, 30)
        .on_edge(edge)
}

fn classic(width: i32, locked: bool, c: TaskbarCounts, bands: Bands) -> TaskbarLayout {
    let m = Metrics::default();
    let span = BarSpan { edge: Edge::Bottom, length: width, thickness: m.taskbar_height };
    let clock = ClockText { time: 30, date: 30 };
    TaskbarLayout::compute_on(&m, &TaskbarShape::CLASSIC, span, locked, c, clock, bands)
}

fn parts(l: &TaskbarLayout) -> Vec<(TaskbarHit, Rect)> {
    let mut v = vec![(TaskbarHit::Start, l.start)];
    let mut all = |rects: &[Rect], hit: fn(usize) -> TaskbarHit| {
        v.extend(rects.iter().enumerate().map(|(i, r)| (hit(i), *r)));
    };
    all(&l.grips, TaskbarHit::Grip);
    all(&l.quick, TaskbarHit::Quick);
    all(&l.pager, TaskbarHit::Pager);
    all(&l.tasks, TaskbarHit::Task);
    all(&l.tray, TaskbarHit::Tray);
    v.extend(l.quick_more.map(|r| (TaskbarHit::QuickMore, r)));
    v.extend(l.more.map(|r| (TaskbarHit::More, r)));
    v.extend(l.chevron.map(|r| (TaskbarHit::Chevron, r)));
    v.extend(l.meter.map(|r| (TaskbarHit::Meter, r)));
    v.extend(l.show_desktop.map(|r| (TaskbarHit::ShowDesktop, r)));
    if !l.clock.is_empty() {
        v.push((TaskbarHit::Clock, l.clock));
    }
    v
}

fn counts(quick: usize, tasks: usize, tray: usize) -> TaskbarCounts {
    TaskbarCounts {
        quick,
        pager: 0,
        tasks,
        tray,
        show_desktop: false,
        chevron: false,
        ..TaskbarCounts::default()
    }
}

fn classic_row(n: usize) -> TaskbarLayout {
    TaskbarLayout::compute(
        &Metrics::default(),
        &TaskbarShape::CLASSIC,
        800,
        true,
        counts(0, n, 0),
        30,
    )
}

fn classic_column(edge: Edge, t: i32, c: TaskbarCounts, locked: bool) -> TaskbarLayout {
    let span = BarSpan { edge, length: 600, thickness: t };
    let clock = ClockText { time: 30, date: 0 };
    TaskbarLayout::compute_on(
        &Metrics::default(),
        &TaskbarShape::CLASSIC,
        span,
        locked,
        c,
        clock,
        Bands::default(),
    )
}

fn look_column(
    interface: crate::interface::Interface,
    edge: Edge,
    (t, length): (i32, i32),
    c: TaskbarCounts,
    clock: ClockText,
    bands: Bands,
) -> TaskbarLayout {
    let theme = crate::interfaces::theme_for(interface);
    let span = BarSpan { edge, length, thickness: t };
    TaskbarLayout::compute_on(&theme.metrics, &theme.taskbar_shape(), span, true, c, clock, bands)
}

/// `l` and `st` at the scale of `theme`.
fn painted(
    theme: &crate::theme::Theme,
    l: &TaskbarLayout,
    st: &TaskbarState,
) -> crate::raster::Canvas {
    let text = crate::text::TextRenderer::load(&theme.fonts);
    let mut canvas = crate::raster::Canvas::new(l.width as u32, l.height as u32);
    crate::look::draw_taskbar(&mut canvas, theme, &text, &text, l, st);
    canvas
}

fn arrow_counts(tray: usize, hidden: usize, reveal: i32) -> TaskbarCounts {
    TaskbarCounts { tray, hidden, reveal, chevron: true, ..TaskbarCounts::default() }
}

#[test]
fn a_badge_shows_the_count_up_to_99_then_99_plus() {
    use crate::taskbar::badge_text;
    assert_eq!(badge_text(1), "1");
    assert_eq!(badge_text(99), "99");
    assert_eq!(badge_text(100), "99+");
    assert_eq!(badge_text(u32::MAX), "99+");
}

#[test]
fn a_badge_sits_in_the_buttons_top_right_corner_and_the_label_stops_before_it() {
    use crate::taskbar::{badge_at, label_before_badge};
    let button = Rect::new(100, 10, 160, 24);
    assert_eq!(badge_at(button, 11, 1), (246, 13));
    assert_eq!(badge_at(button.scaled(2), 22, 2), (492, 26));
    let label = Rect::new(124, 10, 132, 24);
    assert_eq!(label_before_badge(label, 246, 1), Rect::new(124, 10, 120, 24));
    assert_eq!(
        label_before_badge(label, 100, 1).width,
        0,
        "a badge over the whole label leaves none"
    );
}

#[test]
fn a_pager_underline_in_a_short_cell_stays_under_the_baseline() {
    crate::pins::fonts();
    let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
    for d in [1, 2] {
        for h in 8..=24 {
            let r = Rect::new(0, 0, 24 * d, h * d);
            let size = 11 * d as u32;
            let base = (text.baseline(r, PAGER_BOLD, size)).expect("the pager font loads");
            let line = pager_underline(&text, r, size, d);
            assert!(
                line.y >= base,
                "{h} px cell at {d}x: the line starts at or under the baseline {base}, got {line:?}"
            );
        }
    }
}
