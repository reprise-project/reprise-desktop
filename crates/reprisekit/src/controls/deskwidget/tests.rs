use super::*;
use crate::interface::Interface;
use crate::interfaces::theme_for;

#[test]
fn the_clock_ticks_on_the_next_second_or_minute() {
    let at = Duration::from_millis(1_000_000_250);
    assert_eq!(next_tick(true, at), Duration::from_millis(750 + 5));
    // 1_000_000_250 ms is 40.25 s into its minute.
    assert_eq!(next_tick(false, at), Duration::from_millis(19_750 + 5));
    assert_eq!(
        next_tick(false, Duration::from_secs(60)),
        Duration::from_millis(60_005),
        "a minute's start waits the whole next minute"
    );
}

#[test]
fn a_clock_without_seconds_stays_the_same_through_its_minute() {
    for face in [Face::Analog, Face::Digital] {
        let at = |seconds, s| Clock::new(face, seconds, (9, 30, s), "9:30", "Monday");
        assert_eq!(at(false, 15), at(false, 59));
        assert_ne!(at(true, 15), at(true, 16));
    }
}

#[test]
fn the_meter_keeps_a_minute_of_whole_percents_and_repeats_a_missing_sample() {
    let mut m = Meter::new(MeterStyle::Graph);
    m.push(None, Some(0.5));
    assert_eq!((m.cpu_now(), m.memory_now()), (None, Some(50)));
    m.push(Some(0.123), None);
    assert_eq!((m.cpu.clone(), m.memory.clone()), (vec![12], vec![50, 50]));
    for i in 0..100 {
        m.push(Some(f64::from(i) / 100.0), Some(1.5));
    }
    assert_eq!(m.cpu.len(), HISTORY);
    assert_eq!(m.memory.len(), HISTORY);
    assert_eq!((m.cpu_now(), m.memory_now()), (Some(99), Some(100)));
    assert_eq!(m.cpu[0], 40, "the oldest kept is a minute back");
}

#[test]
fn a_widget_spans_whole_cells() {
    let grid = Cell::square(75);
    assert_eq!(span(grid, (129, 129)), (2, 2));
    assert_eq!(span(grid, (150, 75)), (2, 1));
    assert_eq!(span(grid, (151, 10)), (3, 1));
    let spot = Spot { cell: (2, 1), span: (2, 2) };
    let area = Rect::new(0, 30, 800, 600);
    assert_eq!(spot.rect(grid, area), Rect::new(150, 105, 150, 150));
    assert_eq!(spot.panel(grid, area, (130, 140)), Rect::new(160, 110, 130, 140));
    let cells: Vec<_> = spot.cells().collect();
    assert_eq!(cells, vec![(2, 1), (2, 2), (3, 1), (3, 2)]);
}

#[test]
fn placing_keeps_off_other_widgets_and_off_icons_where_it_can() {
    let dims = (6, 4);
    let none = HashSet::new();
    let clock = Spot { cell: (4, 0), span: (2, 2) };
    assert_eq!(place(dims, (2, 2), (4, 0), &[], &none), (4, 0));
    assert_eq!(
        place(dims, (3, 1), (4, 0), &[], &none),
        (3, 0),
        "pulled inside the grid's right edge"
    );
    assert_eq!(
        place(dims, (3, 1), (3, 1), &[clock], &none),
        (3, 2),
        "the nearest spot below the clock"
    );
    let icons = HashSet::from([(3, 2), (4, 2)]);
    assert_eq!(
        place(dims, (2, 1), (3, 2), &[clock], &icons),
        (3, 3),
        "the nearest spot with no icon under it"
    );
    let everywhere: HashSet<_> = (0..6).flat_map(|c| (0..4).map(move |r| (c, r))).collect();
    assert_eq!(
        place(dims, (2, 1), (3, 2), &[clock], &everywhere),
        (3, 2),
        "icons everywhere: they make way"
    );
    let full = [Spot { cell: (0, 0), span: (6, 4) }];
    assert_eq!(place(dims, (2, 2), (9, 9), &full, &none), (4, 2), "no room: kept in the grid");
}

fn sample(kind: Kind, alt: bool) -> Content {
    match kind {
        Kind::Clock if alt => Content::Clock(Clock::new(
            Face::Digital,
            true,
            (15, 39, 7),
            "15:39:07",
            "Monday, November 2",
        )),
        Kind::Clock => Content::Clock(Clock::new(Face::Analog, true, (10, 9, 30), "", "")),
        Kind::Calendar => {
            let mut cal = Calendar::new(2026, 11, None, 1);
            cal.today = Some((2026, 11, 2));
            Content::Calendar(cal)
        }
        Kind::Meter => {
            let mut m = Meter::new(if alt { MeterStyle::Graph } else { MeterStyle::Bars });
            for i in 0..HISTORY {
                let wave = (i % 20) as f64 / 20.0;
                m.push(Some(wave), Some(0.42));
            }
            Content::Meter(m)
        }
    }
}

fn samples() -> Vec<(String, Content)> {
    Kind::ALL
        .into_iter()
        .flat_map(|k| [false, true].map(|alt| (k, alt)))
        .filter(|&(k, alt)| k != Kind::Calendar || !alt)
        .map(|(k, alt)| (format!("{}{}", k.name(), if alt { " alt" } else { "" }), sample(k, alt)))
        .collect()
}

fn drawn(i: Interface, scale: i32, content: &Content) -> (Canvas, Theme) {
    let theme = theme_for(i).scaled(scale);
    let text = TextRenderer::load(&theme.fonts);
    (draw(&theme, &text, content), theme)
}

#[test]
fn under_high_contrast_glass_a_widget_writes_and_graphs_in_the_schemes_colors() {
    let mut full = Meter::new(MeterStyle::Graph);
    for _ in 0..HISTORY {
        full.push(Some(1.0), Some(0.0));
    }
    let contents = [
        ("time", sample(Kind::Clock, true)),
        ("bars", sample(Kind::Meter, false)),
        ("graphs", Content::Meter(full)),
    ];
    for (name, theme) in crate::schemes::high_contrast_glass() {
        let text = TextRenderer::load(&theme.fonts);
        let (cs, m) = (&theme.colors, panel::margin(&theme));
        for (what, content) in &contents {
            let c = draw(&theme, &text, content);
            let at = |x: i32, y: i32| c.get(m.left + x, m.top + y);
            let (w, h) = size(content, &theme.controls());
            let writes =
                (PAD..h - PAD).any(|y| (PAD..w - PAD).any(|x| at(x, y) == cs.button_text.argb()));
            assert!(writes, "{name}: {what}");
            if *what == "graphs" {
                let gw = (w - 3 * PAD) / 2;
                let top = PAD + LABEL_H + 2;
                assert_eq!(at(PAD + gw / 2, top + 2), cs.hilight.argb(), "{name}: line");
                let idle = at(2 * PAD + gw + gw / 2, top + GRAPH_H / 2);
                assert_eq!(idle, cs.window.argb(), "{name}: well");
            }
        }
    }
}

#[test]
fn a_columns_few_points_draw_it_as_the_whole_line_would() {
    for (w, k) in [(89.0, 1.0), (178.0, 2.0), (267.0, 3.0), (40.0, 1.0)] {
        for n in [1, 2, 30, HISTORY] {
            let step = w / (HISTORY - 1) as f64;
            let pts: Vec<(f64, f64)> =
                (0..n).map(|i| (w - i as f64 * step, 0.5 + (i * 37 % 30) as f64)).collect();
            for x in 0..w as i32 {
                let x = f64::from(x);
                let few = near(&pts, step, x, k);
                assert!(few.len() as f64 <= (3.0 * k + 1.0) / step + 3.0, "{w} {n}: {}", few.len());
                for y in 0..32 {
                    let y = f64::from(y);
                    let on = |pts| shape::stroke(x, y, pts, k);
                    assert_eq!(on(few), on(&pts), "{w} {n}: ({x}, {y})");
                }
            }
        }
    }
}

#[test]
fn the_graph_draws_its_line_at_the_level_of_its_samples() {
    let theme = theme_for(Interface::Classic);
    let p = theme.paint();
    let cs = &theme.colors;
    let r = Rect::new(0, 0, 61, 22);
    let graph = |values: &[u8]| {
        let mut c = Canvas::new(61, 22);
        draw_graph(&mut c, &p, r, values, false);
        c
    };
    let ink = cs.hilight.argb();
    assert_eq!(graph(&[100; HISTORY]).get(30, 2), ink, "full along the well's top");
    assert_eq!(graph(&[0; HISTORY]).get(30, 19), ink, "idle along its foot");
    assert_eq!(graph(&[]).get(30, 10), cs.window.argb(), "no samples: a blank well");
}

use crate::pins::fnv;

#[test]
fn each_widget_pins_in_each_look_at_scale_1_and_2() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for scale in [1, 2] {
            for (name, content) in samples() {
                got.push((format!("{i:?} {scale} {name}"), fnv(&drawn(i, scale, &content).0)));
            }
        }
    }
    crate::pins::check("deskwidget", &got);
}

#[test]
fn the_meter_reads_out_two_ranges_and_the_clock_its_time() {
    let theme = theme_for(Interface::Classic);
    let text = TextRenderer::load(&theme.fonts);
    let cm = theme.controls();
    let mut tree = Tree::new(access::node(Role::Window, Rect::new(0, 0, 500, 500)));
    let meter = sample(Kind::Meter, false);
    let g =
        access(&meter, Rect::new(10, 10, 210, 54), &cm, &text, 11, &mut tree, access::ROOT, "m");
    assert_eq!(tree.get(g).and_then(|n| n.label()), Some("System Meter"));
    let cpu = tree.find(Role::ProgressIndicator, "CPU").and_then(|id| tree.get(id));
    assert_eq!(cpu.and_then(|n| n.numeric_value()), Some(95.0));
    for face in [Face::Analog, Face::Digital] {
        let clock = Content::Clock(Clock::new(face, false, (15, 39, 0), "3:39 PM", "Mo & Tu"));
        let r = Rect::new(0, 0, 129, 129);
        access(&clock, r, &cm, &text, 11, &mut tree, access::ROOT, format!("{face:?}"));
    }
    let said = tree.nodes().filter(|(_, n)| n.value() == Some("3:39 PM, Mo & Tu"));
    assert_eq!(said.count(), 2, "each face reads out the time and the date with its &");
}
