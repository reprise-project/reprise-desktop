use super::*;
use crate::glass;
use crate::interface::Interface;
use crate::interfaces::{small_bar, theme_for, theme_with};
use crate::theme::Theme;

/// Classic (28 px rows) on `edge`, `rows` rows of an 800 px bar, locked, with a 30 px clock.
fn classic_rows(edge: Edge, rows: i32, c: TaskbarCounts) -> TaskbarLayout {
    let m = Metrics::default();
    let span = BarSpan {
        edge,
        length: 800,
        thickness: rows * m.taskbar_height,
    };
    let clock = ClockText { time: 30, date: 30 };
    TaskbarLayout::compute_on(
        &m,
        &TaskbarShape::CLASSIC,
        span,
        true,
        c,
        clock,
        Bands::default(),
    )
}

/// Every interface's theme with the label its tests name it by: Glass and Onyx also with small
/// icons.
pub(super) fn every_bar() -> Vec<(&'static str, Theme)> {
    let onyx = glass::Settings {
        style: glass::Style::Onyx,
        ..glass::Settings::default()
    };
    let mut small = theme_for(Interface::Glass);
    small_bar(&mut small, &glass::Settings::default());
    let onyx_theme = theme_with(Interface::Glass, Default::default(), false, &onyx);
    let mut onyx_small = onyx_theme.clone();
    small_bar(&mut onyx_small, &onyx);
    vec![
        ("classic", theme_for(Interface::Classic)),
        ("blue", theme_for(Interface::Blue)),
        ("glass", theme_for(Interface::Glass)),
        ("glass-small", small),
        ("onyx", onyx_theme),
        ("onyx-small", onyx_small),
    ]
}

/// `theme`'s bar `rows` rows deep along a 900 px Bottom edge.
pub(super) fn bar_of(theme: &Theme, rows: i32, c: TaskbarCounts, locked: bool) -> TaskbarLayout {
    let span = BarSpan {
        edge: Edge::Bottom,
        length: 900,
        thickness: rows * theme.metrics.taskbar_height,
    };
    let clock = ClockText { time: 40, date: 60 };
    let shape = theme.taskbar_shape();
    TaskbarLayout::compute_on(
        &theme.metrics,
        &shape,
        span,
        locked,
        c,
        clock,
        Bands::default(),
    )
}

#[test]
fn a_bar_counts_its_rows_in_whole_bar_heights() {
    let m = Metrics::default();
    assert_eq!(bar_rows(&m, 28), 1);
    assert_eq!(bar_rows(&m, 55), 1, "a part row is no row");
    assert_eq!(bar_rows(&m, 56), 2);
    assert_eq!(bar_rows(&m, 84), 3);
    assert_eq!(bar_rows(&m, 0), 1, "at least one");
}

#[test]
fn task_buttons_keep_their_width_and_fill_the_top_row_before_the_next() {
    let one = classic_rows(Edge::Bottom, 1, counts(0, 3, 0));
    let two = classic_rows(Edge::Bottom, 2, counts(0, 3, 0));
    assert_eq!(two.rows(), 2);
    assert_eq!(
        two.tasks, one.tasks,
        "three buttons fit the top row at their widest"
    );
    let many = classic_rows(Edge::Bottom, 2, counts(0, 12, 0));
    let top = many.tasks[0].y;
    let in_top = many.tasks.iter().filter(|r| r.y == top).count();
    assert_eq!(many.tasks.len(), 12, "two rows hold twelve");
    assert!(in_top >= 6, "the top row fills first");
    assert!(
        many.tasks
            .windows(2)
            .all(|p| p[1].y > p[0].y || p[1].x > p[0].x),
        "row by row, left to right"
    );
    assert_eq!(
        many.tasks[in_top].y,
        top + 28,
        "the next row is one bar row down"
    );
    assert_eq!(
        many.tasks[in_top].x, many.tasks[0].x,
        "each row starts where the first does"
    );
}

#[test]
fn buttons_shrink_only_once_every_row_is_full_and_the_rest_wait_behind_the_last_rows_more() {
    let two = classic_rows(Edge::Bottom, 2, counts(0, 20, 0));
    let one = classic_rows(Edge::Bottom, 1, counts(0, 10, 0));
    assert_eq!(
        two.tasks[0].width, one.tasks[0].width,
        "twenty over two rows: ten a row"
    );
    assert_eq!(two.more, None);
    let two = classic_rows(Edge::Bottom, 2, counts(0, 60, 0));
    let more = two.more.expect("a » once the rows are full");
    let last = two.tasks.last().unwrap();
    assert_eq!(more.y, last.y, "the » ends the last row");
    assert!(more.y > two.tasks[0].y);
}

#[test]
fn a_top_bar_of_rows_is_the_bottom_one_turned_over() {
    let bottom = classic_rows(Edge::Bottom, 2, counts(2, 12, 3));
    let top = classic_rows(Edge::Top, 2, counts(2, 12, 3));
    let turn = |r: Rect| Rect::new(r.x, 56 - r.bottom(), r.width, r.height);
    assert_eq!(
        top.start,
        turn(bottom.start),
        "Start sits in the row by the windows"
    );
    assert_eq!(
        top.tasks,
        bottom.tasks.iter().map(|&r| turn(r)).collect::<Vec<_>>()
    );
    assert_eq!(
        top.tray,
        bottom.tray.iter().map(|&r| turn(r)).collect::<Vec<_>>()
    );
}

#[test]
fn classic_start_keeps_its_one_row_size_in_the_top_row() {
    let one = classic_rows(Edge::Bottom, 1, counts(0, 1, 0));
    let three = classic_rows(Edge::Bottom, 3, counts(0, 1, 0));
    assert_eq!(three.start, one.start);
}

#[test]
fn the_tray_takes_one_row_of_icons_per_bar_row_in_as_few_columns_as_hold_them() {
    let l = classic_rows(Edge::Bottom, 2, counts(0, 1, 5));
    let ys: Vec<i32> = l.tray.iter().map(|r| r.y).collect();
    assert_eq!(
        ys,
        [ys[0], ys[0], ys[0], ys[0] + 28, ys[0] + 28],
        "three, then two"
    );
    assert_eq!(
        l.tray[3].x, l.tray[0].x,
        "the second row starts under the first"
    );
    assert!(
        l.tray[2].right() <= l.clock.x,
        "the grid ends before the clock"
    );
    let one = classic_rows(Edge::Bottom, 1, counts(0, 1, 5));
    assert_eq!(
        l.tray[2].right(),
        one.tray[4].right(),
        "it ends where the row did"
    );
    assert_eq!(l.clock.height, 56 - 4 - 2, "the clock spans every row");
    assert_eq!(
        l.notification.height, l.clock.height,
        "and so does its well"
    );
}

#[test]
fn quick_launch_takes_every_row_in_as_few_columns_as_hold_it() {
    let l = classic_rows(Edge::Bottom, 2, counts(5, 1, 0));
    let ys: Vec<i32> = l.quick.iter().map(|r| r.y).collect();
    let y = ys[0];
    assert_eq!(ys, [y, y, y, y + 28, y + 28]);
    assert_eq!(l.quick[3].x, l.quick[0].x);
    assert_eq!(l.quick_more, None);
    let one = classic_rows(Edge::Bottom, 1, counts(5, 1, 0));
    assert!(
        l.tasks[0].x < one.tasks[0].x,
        "the narrower band leaves the tasks more room"
    );
}

#[test]
fn a_dropped_quick_launch_button_counts_the_cells_before_it_row_by_row() {
    let l = classic_rows(Edge::Bottom, 2, counts(4, 1, 0));
    let [a, _, c, _] = [l.quick[0], l.quick[1], l.quick[2], l.quick[3]];
    assert_eq!(l.drop_slot(a.x + 1, a.y + 1), 0);
    assert_eq!(
        l.drop_slot(c.x + 1, c.y + 1),
        2,
        "the second row follows the first"
    );
    assert_eq!(l.drop_slot(c.right() - 1, c.y + 1), 3);
}

#[test]
fn a_press_in_an_empty_spot_of_a_row_hits_nothing_and_the_margin_past_the_last_row_takes_its_cell()
{
    let few = classic_rows(Edge::Bottom, 2, counts(3, 3, 3));
    let t = few.tasks[0];
    assert_eq!(few.rows(), 2);
    assert_eq!(
        few.hit(t.x + 5, t.y + 28 + 2),
        TaskbarHit::Nothing,
        "the empty row under a button is empty"
    );
    assert_eq!(few.hit(t.x + 5, few.height - 1), TaskbarHit::Nothing);
    assert_eq!(
        few.hit(few.tray[1].x + 1, few.tray[2].y + 1),
        TaskbarHit::Nothing,
        "an empty tray cell"
    );
    assert_eq!(
        few.hit(few.quick[1].x + 1, few.quick[2].y + 1),
        TaskbarHit::Nothing,
        "an empty Quick Launch cell"
    );
    let many = classic_rows(Edge::Bottom, 2, counts(0, 12, 0));
    let k = many
        .tasks
        .iter()
        .position(|r| r.y > many.tasks[0].y)
        .unwrap();
    let b = many.tasks[k];
    assert_eq!(
        many.hit(b.x + 2, many.height - 1),
        TaskbarHit::Task(k),
        "the screen-edge margin takes the last row's button"
    );
    let top = classic_rows(Edge::Top, 2, counts(0, 3, 0));
    let t = top.tasks[0];
    assert_eq!(
        top.hit(t.x + 5, t.y - 28 + 2),
        TaskbarHit::Nothing,
        "a top bar too"
    );
    assert_eq!(top.hit(t.x + 5, 0), TaskbarHit::Nothing);
}

#[test]
fn along_the_task_buttons_of_rows_counts_only_the_pointers_row() {
    let l = classic_rows(Edge::Bottom, 2, counts(0, 12, 0));
    let k = l.tasks.iter().position(|r| r.y > l.tasks[0].y).unwrap();
    let b = l.tasks[k];
    assert_eq!(l.along_tasks(b.x + 1, b.y + 1), Some(AlongTasks::Button(k)));
    assert_eq!(
        l.along_tasks(b.x + 1, l.tasks[0].y + 1),
        Some(AlongTasks::Button(0))
    );
    let last = l.tasks.last().unwrap();
    assert_eq!(
        l.along_tasks(last.right() + 4, last.y + 1),
        None,
        "past the last button of its row"
    );
}

#[test]
fn the_screen_edge_under_start_opens_start_on_a_bar_of_rows_as_on_one_row() {
    let c = counts(3, 8, 4);
    for (name, theme) in every_bar() {
        for edge in [Edge::Bottom, Edge::Top] {
            let bar = |rows: i32| {
                let span = BarSpan {
                    edge,
                    length: 900,
                    thickness: rows * theme.metrics.taskbar_height,
                };
                let clock = ClockText { time: 40, date: 60 };
                let shape = theme.taskbar_shape();
                TaskbarLayout::compute_on(
                    &theme.metrics,
                    &shape,
                    span,
                    true,
                    c,
                    clock,
                    Bands::default(),
                )
            };
            let one = bar(1);
            for rows in [2, 3] {
                let l = bar(rows);
                let rim = if edge == Edge::Bottom {
                    l.height - 1
                } else {
                    0
                };
                let rim1 = if edge == Edge::Bottom {
                    one.height - 1
                } else {
                    0
                };
                assert_eq!(
                    l.hit(l.start.x + 1, rim),
                    TaskbarHit::Start,
                    "{name} {edge:?} {rows} rows: the screen edge under Start"
                );
                assert_eq!(
                    l.hit(0, rim),
                    one.hit(0, rim1),
                    "{name} {edge:?} {rows} rows: the screen's corner"
                );
            }
        }
    }
}

#[test]
fn a_gap_among_rows_of_units_counts_the_earlier_rows_then_the_centres_passed() {
    let l = classic_rows(Edge::Bottom, 2, counts(0, 12, 0));
    let rows = l.task_rows();
    let units = l.along_rects(&l.tasks);
    let in_top = units.iter().filter(|r| r.y == units[0].y).count();
    let b = units[1];
    assert_eq!(rows.gap(&units, b.x + b.width / 2, b.y + 1), 2);
    assert_eq!(rows.gap(&units, b.x + b.width / 2 - 1, b.y + 1), 1);
    let r1 = units[in_top];
    assert_eq!(
        rows.gap(&units, r1.x, r1.y + 1),
        in_top,
        "the second row starts after every unit of the first"
    );
    assert_eq!(
        rows.gap(&units, r1.x, l.height + 40),
        in_top,
        "past the bar: the last row"
    );
    let one = classic_rows(Edge::Bottom, 1, counts(0, 4, 0));
    let units = one.along_rects(&one.tasks);
    for at in [0, units[1].x + units[1].width / 2, 900] {
        assert_eq!(TaskRows::ONE.gap(&units, at, 999), slot_at(&units, at));
        assert_eq!(one.task_rows().gap(&units, at, -5), slot_at(&units, at));
    }
}

#[test]
fn a_tray_of_rows_holds_as_many_cells_as_its_columns_do_on_every_row() {
    let narrow = |rows: i32| {
        let m = Metrics::default();
        let span = BarSpan {
            edge: Edge::Bottom,
            length: 260,
            thickness: rows * m.taskbar_height,
        };
        let clock = ClockText { time: 30, date: 30 };
        let c = counts(0, 1, 16);
        TaskbarLayout::compute_on(
            &m,
            &TaskbarShape::CLASSIC,
            span,
            true,
            c,
            clock,
            Bands::default(),
        )
    };
    let one = narrow(1);
    let two = narrow(2);
    assert!(one.tray.len() < 16, "one row cannot hold sixteen");
    let cols = |l: &TaskbarLayout| {
        let mut xs: Vec<i32> = l.tray.iter().map(|r| r.x).collect();
        xs.sort();
        xs.dedup();
        xs.len()
    };
    assert_eq!(
        two.tray.len(),
        (2 * one.tray.len()).min(16),
        "two rows hold the cells of two"
    );
    assert!(cols(&two) <= one.tray.len());
    assert!(two.tray.iter().all(|r| r.right() <= two.clock.x));
}

#[test]
fn the_glass_up_cell_stands_before_the_tray_grid_centred_down_the_rows() {
    let theme = theme_for(Interface::Glass);
    let c = TaskbarCounts {
        tasks: 2,
        tray: 4,
        chevron: true,
        ..TaskbarCounts::default()
    };
    let l = bar_of(&theme, 2, c, true);
    let up = l.chevron.expect("the ^ cell");
    let one = bar_of(&theme, 1, c, true);
    let up1 = one.chevron.unwrap();
    assert_eq!(l.tray.len(), 4, "every icon in the grid");
    assert_eq!(
        l.tray[0].x - up.x,
        one.tray[0].x - up1.x,
        "its gap before the grid"
    );
    assert_eq!(
        up.y - up1.y,
        theme.metrics.taskbar_height / 2,
        "between the two rows"
    );
}

#[test]
fn the_up_cell_offered_in_a_tray_drag_stands_where_it_is_laid_down_the_rows() {
    for (name, theme) in every_bar() {
        for rows in [2, 3] {
            let with = |chevron, hide_offer| {
                let c = TaskbarCounts {
                    tasks: 2,
                    tray: 4,
                    chevron,
                    hide_offer,
                    ..TaskbarCounts::default()
                };
                bar_of(&theme, rows, c, true)
                    .chevron
                    .expect("the ^ cell or arrow")
            };
            assert_eq!(
                with(false, true).y,
                with(true, false).y,
                "{name}, {rows} rows"
            );
        }
    }
}

#[test]
fn every_interface_spans_its_rows_with_its_bands_show_desktop_and_start() {
    for (name, theme) in every_bar() {
        let c = TaskbarCounts {
            quick: 3,
            tasks: 8,
            tray: 4,
            show_desktop: true,
            ..TaskbarCounts::default()
        };
        let h = theme.metrics.taskbar_height;
        let one = bar_of(&theme, 1, c, true);
        assert_eq!(one.rows(), 1, "{name}");
        for rows in [2, 3] {
            let l = bar_of(&theme, rows, c, true);
            assert_eq!(l.rows(), rows, "{name}");
            assert_eq!(l.height, rows * h, "{name}: {rows} whole rows");
            let sd = l.show_desktop.expect("Show desktop");
            let sd1 = one.show_desktop.unwrap();
            assert_eq!(
                sd.bottom() - sd1.bottom(),
                (rows - 1) * h,
                "{name}: the strip spans the bar"
            );
            assert_eq!(l.tray.len(), 4, "{name}");
            let rows_of = |v: &[Rect]| {
                let mut ys: Vec<i32> = v.iter().map(|r| r.y).collect();
                ys.dedup();
                ys.len()
            };
            // n cells in as few columns as `rows` rows hold, then as few rows as those columns need.
            let used = |n: i32| {
                let cols = (n + rows - 1) / rows;
                ((n + cols - 1) / cols) as usize
            };
            assert_eq!(rows_of(&l.tray), used(4), "{name}: the tray takes the rows");
            assert_eq!(rows_of(&l.quick), used(3), "{name}: Quick Launch too");
            if theme.taskbar_shape().orb {
                let d = l.start_disc.expect("the disc inside the bar");
                assert!(
                    (2 * d.y + d.height - l.height).abs() <= 1,
                    "{name}: the disc {d:?} is centred down the bar"
                );
                assert_eq!(
                    2 * (d.x - l.start.x) + d.width,
                    l.start.width,
                    "{name}: and across Start"
                );
                assert_eq!(l.start_above, None, "{name}: and stands inside it");
                assert_eq!(l.disc_past_bar(), None, "{name}");
            } else {
                assert_eq!(l.start, one.start, "{name}: Start keeps its top-row place");
            }
        }
    }
}

/// `theme`'s locked bar of `rows` rows at scale `s`: three Quick Launch cells, eight titled task
/// buttons, four tray cells, the clock and Show desktop.
fn drawn_rows(theme: &Theme, rows: i32, s: i32) -> crate::raster::Canvas {
    use crate::text::TextRenderer;
    let c = TaskbarCounts {
        quick: 3,
        tasks: 8,
        tray: 4,
        show_desktop: true,
        ..TaskbarCounts::default()
    };
    let l = bar_of(theme, rows, c, true).scaled(s);
    let theme = theme.scaled(s);
    let text = TextRenderer::load(&theme.fonts);
    let st = TaskbarState {
        tasks: (1..=8)
            .map(|k| TaskEntry {
                title: format!("Document {k}"),
                active: k == 3,
                attention: Attention::None,
                icon: None,
                glow: None,
                keep: 0,
            })
            .collect(),
        clock: clock_for(&l),
        ..TaskbarState::default()
    };
    let mut canvas = crate::raster::Canvas::new(l.width as u32, l.height as u32);
    crate::look::draw_taskbar(&mut canvas, &theme, &text, &text, &l, &st);
    canvas
}

/// The clock text the host gives `l`'s clock lines.
fn clock_for(l: &TaskbarLayout) -> String {
    match l.clock_lines {
        Some(c) if c.weekday.is_some() => "10:58\nTuesday\n12/8/2026".into(),
        Some(_) => "10:58\n12/8/2026".into(),
        None => "10:58".into(),
    }
}

#[test]
fn a_bar_of_rows_shows_the_weekday_and_the_date_under_the_time_when_they_fit() {
    let c = counts(0, 1, 0);
    let one = classic_rows(Edge::Bottom, 1, c);
    assert_eq!(one.clock_lines, None, "one Classic row: the time alone");
    let two = classic_rows(Edge::Bottom, 2, c);
    let lines = two.clock_lines.expect("lines at two rows");
    let [time, date] = lines.baselines;
    let day = lines.weekday.expect("room for the weekday");
    assert!(
        time < day && day < date,
        "time, weekday, date down the clock"
    );
    assert!(lines.height <= two.clock.height);
    let grown = TaskbarShape {
        line_growth: 6,
        ..TaskbarShape::CLASSIC
    };
    let tall = grown
        .row_clock_lines(two.clock.height)
        .expect("two grown lines fit");
    assert_eq!(tall.weekday, None, "grown text drops the weekday first");
    assert_eq!(grown.row_clock_lines(20), None, "and then the date");
    for (name, theme) in every_bar() {
        let l = bar_of(&theme, 2, c, true);
        let lines = l.clock_lines.unwrap_or_else(|| panic!("{name}: lines"));
        assert!(lines.weekday.is_some(), "{name}: the weekday at two rows");
    }
}

#[test]
fn a_bar_of_one_two_and_three_rows_pins_in_every_interface_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, theme) in every_bar() {
        for s in [1, 2] {
            let mut seen = Vec::new();
            for rows in 1..=3 {
                let h = crate::pins::fnv(&drawn_rows(&theme, rows, s));
                assert!(
                    !seen.contains(&h),
                    "{name} {rows} rows at {s}: a bar of its own"
                );
                seen.push(h);
                got.push((format!("{name} {rows} rows {s}"), h));
            }
        }
    }
    crate::pins::check("taskbar/rows", &got);
}

#[test]
fn an_unlocked_bar_drags_its_rows_by_its_inner_edge_past_start() {
    let m = Metrics::default();
    let c = counts(0, 2, 0);
    let span = |edge| BarSpan {
        edge,
        length: 800,
        thickness: 56,
    };
    let lay = |edge, locked| {
        let clock = ClockText { time: 30, date: 30 };
        let shape = TaskbarShape::CLASSIC;
        TaskbarLayout::compute_on(&m, &shape, span(edge), locked, c, clock, Bands::default())
    };
    assert_eq!(
        lay(Edge::Bottom, true).resize,
        None,
        "a locked bar keeps its size"
    );
    let bottom = lay(Edge::Bottom, false);
    let r = bottom.resize.expect("an unlocked bar's edge");
    assert_eq!((r.y, r.height, r.right()), (0, RESIZE_W, 800));
    assert_eq!(r.x, bottom.start.right());
    assert_eq!(bottom.hit(400, 1), TaskbarHit::Resize);
    assert_eq!(
        bottom.hit(bottom.start.x + 2, bottom.start.y + 1),
        TaskbarHit::Start
    );
    let top = lay(Edge::Top, false);
    assert_eq!(top.resize.map(|r| r.bottom()), Some(56), "a top bar's foot");
    assert_eq!(top.hit(400, 54), TaskbarHit::Resize);
}
