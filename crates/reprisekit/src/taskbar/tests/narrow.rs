use super::rows::every_bar;
use super::*;
use crate::theme::Theme;

/// More of everything than a 200 px bar holds.
fn full() -> TaskbarCounts {
    TaskbarCounts {
        quick: 3,
        pager: 4,
        tasks: 6,
        tray: 8,
        items: 6,
        show_desktop: true,
        meter: Some((60, 22)),
        ..TaskbarCounts::default()
    }
}

/// `theme`'s bar `length` px long, `rows` deep on a Bottom or Top `edge`, its clock as wide as
/// that of a 12-hour locale.
fn bar(
    theme: &Theme,
    (edge, rows): (Edge, i32),
    length: i32,
    locked: bool,
    c: TaskbarCounts,
    tasks_first: bool,
) -> TaskbarLayout {
    let shape = theme.taskbar_shape();
    let px = theme.fonts.size_px as i32;
    let clock = ClockText {
        time: 5 * px,
        date: 6 * px,
    };
    let thickness = if edge.is_side() {
        shape.side_width(&theme.metrics, 0, length, clock.time)
    } else {
        rows * theme.metrics.taskbar_height
    };
    let span = BarSpan {
        edge,
        length,
        thickness,
    };
    let bands = Bands {
        tasks_first,
        first_width: None,
    };
    TaskbarLayout::compute_on(&theme.metrics, &shape, span, locked, c, clock, bands)
}

/// Every part `l` draws with what a press on it hits.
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

fn assert_clear(l: &TaskbarLayout, what: &str) {
    let all = parts(l);
    let whole = Rect::new(0, 0, l.width, l.height);
    for (i, (hit, r)) in all.iter().enumerate() {
        assert_eq!(r.intersect(&whole), *r, "{what}: {hit:?} stays on the bar");
        for (other, o) in &all[..i] {
            assert!(
                r.intersect(o).is_empty(),
                "{what}: {hit:?} {r:?} is clear of {other:?} {o:?}"
            );
        }
    }
}

const PLACES: [(Edge, i32); 6] = [
    (Edge::Bottom, 1),
    (Edge::Top, 1),
    (Edge::Bottom, 2),
    (Edge::Bottom, 3),
    (Edge::Left, 1),
    (Edge::Right, 1),
];

#[test]
fn no_two_parts_of_a_bar_100_to_800_px_long_overlap_and_all_stay_inside_it() {
    for (name, theme) in every_bar() {
        for pct in [100, 200] {
            let theme = theme.with_text_size(pct);
            for place in PLACES {
                for (locked, tasks_first) in
                    [(true, false), (false, false), (true, true), (false, true)]
                {
                    // A 200 px screen at scale 2 is 100 px long.
                    let mut last: Option<TaskbarLayout> = None;
                    for length in 100..=800 {
                        let l = bar(&theme, place, length, locked, full(), tasks_first);
                        let what = format!(
                            "{name} at {pct}%, {place:?}, {length} px, locked {locked}, \
                             tasks first {tasks_first}"
                        );
                        assert_clear(&l, &what);
                        assert!(!l.start.is_empty(), "{what}: Start");
                        let small = pct > 100 || length < 200;
                        // On two or three rows the way to the folded items outlasts the clock.
                        let clock = !l.clock.is_empty() || (place.1 > 1 && l.chevron.is_some());
                        assert!(small || clock, "{what}: the clock");
                        if !l.pager.is_empty() {
                            assert_eq!(l.tray.len() + l.tray_folded, 8, "{what}: every tray cell");
                            assert_eq!(l.tray_dropped, 0, "{what}: built-in cells go later");
                            assert_eq!(l.chevron.is_some(), l.tray_folded > 0, "{what}");
                        }
                        if let Some(shorter) = &last {
                            assert!(l.tray_folded <= shorter.tray_folded, "{what}: folds less");
                            assert!(l.pager.len() >= shorter.pager.len(), "{what}: the pager");
                        }
                        last = Some(l);
                    }
                }
            }
        }
    }
}

#[test]
fn a_bar_short_of_room_folds_its_tray_before_quick_launch_the_pager_and_the_clock_go() {
    for (name, theme) in every_bar() {
        for length in 200..=800 {
            let l = bar(&theme, (Edge::Bottom, 1), length, true, full(), false);
            let tools = !l.quick.is_empty() || l.quick_more.is_some();
            if l.meter.is_none() {
                assert_eq!(l.tray_folded, 6, "{name} {length} px: the items fold first");
            }
            if !tools {
                assert_eq!(l.meter, None, "{name} {length} px: the meter goes first");
            }
            if l.pager.is_empty() {
                assert!(!tools, "{name} {length} px: Quick Launch goes first");
            }
            if l.clock.is_empty() {
                assert!(
                    l.pager.is_empty(),
                    "{name} {length} px: the pager goes first"
                );
            }
            assert!(
                l.chevron.is_some() || l.tray_folded == 0,
                "{name} {length} px: the way to them"
            );
        }
    }
}

#[test]
fn a_bar_with_room_for_everything_gives_up_nothing() {
    let c = TaskbarCounts {
        live: 1,
        tray: 9,
        ..full()
    };
    for (name, theme) in every_bar() {
        for place in PLACES {
            let l = bar(&theme, place, 1600, false, c, false);
            let what = format!("{name} {place:?}");
            assert_eq!((l.tray_folded, l.tray_dropped), (0, 0), "{what}");
            assert_eq!(l.chevron, None, "{what}");
            assert_eq!(
                (l.quick.len(), l.pager.len(), l.tray.len(), l.grips.len()),
                (3, 4, 9, 2),
                "{what}"
            );
            assert!(l.meter.is_some() && l.show_desktop.is_some(), "{what}");
            assert!(!l.clock.is_empty(), "{what}: the clock");
        }
    }
}

#[test]
fn a_short_bar_drops_its_ordinary_cells_one_by_one_then_the_clock_then_live_cells() {
    let c = TaskbarCounts {
        tray: 7,
        items: 0,
        live: 2,
        ..TaskbarCounts::default()
    };
    for (name, theme) in every_bar() {
        for edge in [Edge::Bottom, Edge::Left] {
            let mut seen = Vec::new();
            for length in (60..=600).rev() {
                let l = bar(&theme, (edge, 1), length, true, c, false);
                let step = (l.tray_dropped, l.clock.is_empty(), l.tray.len());
                if seen.last() != Some(&step) {
                    seen.push(step);
                }
            }
            let order = [
                (0, false, 7),
                (1, false, 6),
                (2, false, 5),
                (3, false, 4),
                (4, false, 3),
                (5, false, 2),
                (5, true, 2),
                (5, true, 1),
                (5, true, 0),
            ];
            let mut rest = order.iter();
            assert!(
                seen.iter().all(|s| rest.any(|o| o == s)),
                "{name} {edge:?}: {seen:?}"
            );
            assert_eq!(seen[0], order[0], "{name} {edge:?}");
        }
    }
}

#[test]
fn a_200_px_bar_and_a_360_px_one_at_200_percent_text_show_every_live_cell() {
    for (name, theme) in every_bar() {
        for (length, pct) in [(200, 100), (360, 200)] {
            let theme = theme.with_text_size(pct);
            for place in PLACES {
                for (locked, live) in [true, false]
                    .into_iter()
                    .flat_map(|l| (1..=5).map(move |n| (l, n)))
                {
                    let c = TaskbarCounts {
                        live,
                        tray: 8 + live,
                        chevron: true,
                        hidden: 2,
                        ..full()
                    };
                    let l = bar(&theme, place, length, locked, c, false);
                    let what =
                        format!("{name} {place:?} {length} px, locked {locked}, {live} live");
                    assert_clear(&l, &what);
                    let others = 8 - l.tray_folded - l.tray_dropped;
                    assert_eq!(l.tray.len(), others + live, "{what}");
                }
            }
        }
    }
}

#[test]
fn a_part_left_off_a_short_bar_takes_no_press_and_has_no_node() {
    let laid = |l: &TaskbarLayout, hit: TaskbarHit| parts(l).iter().any(|(h, _)| *h == hit);
    for (name, theme) in every_bar() {
        for place in PLACES {
            let l = bar(&theme, place, 200, true, full(), false);
            for (hit, r) in parts(&l) {
                let (x, y) = (r.x + r.width / 2, r.y + r.height / 2);
                assert_eq!(l.hit(x, y), hit, "{name} {place:?}");
            }
            for y in 0..l.height {
                for x in 0..l.width {
                    let hit = l.hit(x, y);
                    assert!(
                        hit == TaskbarHit::Nothing || laid(&l, hit),
                        "{name} {place:?}: ({x}, {y}) hits {hit:?}, which is not drawn"
                    );
                }
            }
            let names = TaskbarNames {
                quick: vec!["App".into(); 3],
                pager: vec!["Desktop".into(); 4],
                tasks: vec![("Window".into(), false); 6],
                tray: vec!["Icon".into(); 8],
                ..TaskbarNames::default()
            };
            let mut tree = Tree::window("Taskbar", (l.width, l.height));
            access(&l, &names, &mut tree, access::ROOT);
            let nodes = tree
                .nodes()
                .filter(|(_, n)| matches!(n.role(), Role::Button | Role::Label))
                .count();
            assert_eq!(nodes, parts(&l).len(), "{name} {place:?}: a node per part");
            if l.tray_folded > 0
                && let Some((_, n)) = tree
                    .nodes()
                    .find(|(_, n)| n.label() == Some("Show hidden icons"))
            {
                assert_eq!(n.has_popup(), Some(HasPopup::Dialog), "{name} {place:?}");
            }
        }
    }
}

/// `theme`'s 200 px bar on `edge` at scale `s`, with two open windows, two desktops, Quick Launch
/// and four tray items.
fn drawn(theme: &Theme, edge: Edge, s: i32) -> crate::raster::Canvas {
    let c = TaskbarCounts {
        quick: 2,
        pager: 2,
        tasks: 2,
        tray: 4,
        items: 4,
        show_desktop: theme.taskbar_shape().orb,
        ..TaskbarCounts::default()
    };
    let l = bar(theme, (edge, 1), 200, true, c, false).scaled(s);
    let theme = theme.scaled(s);
    let text = crate::text::TextRenderer::load(&theme.fonts);
    let icon = |n: usize| {
        let px = theme.icon_size();
        let shade = 0xFF20_4060 + 0x0030_3030 * n as u32;
        let pixels = vec![shade; (px * px) as usize];
        Some(crate::raster::Canvas::from_pixels(px as u32, px as u32, pixels).into())
    };
    let st = TaskbarState {
        pager: vec![PagerButton::default(); 2],
        tray_icons: (l.tray_folded..4).map(icon).collect(),
        clock: match l.clock_lines {
            Some(_) => "10:58 PM\n12/28/2026".into(),
            None => "10:58 PM".into(),
        },
        ..TaskbarState::default()
    };
    let mut canvas = crate::raster::Canvas::new(l.width as u32, l.height as u32);
    crate::look::draw_taskbar(&mut canvas, &theme, &text, &text, &l, &st);
    canvas
}

#[test]
fn a_200_px_bar_pins_in_every_interface_along_the_bottom_and_down_the_side() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for (name, theme) in every_bar() {
        for edge in [Edge::Bottom, Edge::Left] {
            for s in [1, 2] {
                let c = drawn(&theme, edge, s);
                got.push((format!("{name} {} {s}", edge.name()), crate::pins::fnv(&c)));
            }
        }
    }
    crate::pins::check("taskbar/narrow", &got);
}

/// Start's pixels on a side bar `width` px wide, with the layout and state it was drawn from.
fn side_start(theme: &Theme, width: i32) -> (crate::raster::Canvas, TaskbarLayout) {
    let text = crate::text::TextRenderer::load(&theme.fonts);
    let start = crate::text::TextRenderer::load(
        &(theme.look.style()).map_or(theme.fonts.clone(), |s| s.start_text.font()),
    );
    let span = BarSpan {
        edge: Edge::Left,
        length: 600,
        thickness: width,
    };
    let l = TaskbarLayout::compute_on(
        &theme.metrics,
        &theme.taskbar_shape(),
        span,
        true,
        TaskbarCounts::default(),
        ClockText::default(),
        Bands::default(),
    );
    let mut c = crate::raster::Canvas::new(l.width as u32, l.height as u32);
    crate::look::draw_taskbar(&mut c, theme, &text, &start, &l, &TaskbarState::default());
    (c.copy_rect(l.start), l)
}

#[test]
fn a_side_bars_orb_looks_the_same_in_rows_of_any_height() {
    for (name, theme) in every_bar() {
        if !theme.taskbar_shape().orb {
            continue;
        }
        let mut tall = theme.clone();
        let (want, _) = side_start(&theme, 60);
        for h in [30, 60, 120] {
            tall.metrics.taskbar_height = h;
            let (got, _) = side_start(&tall, 60);
            assert!(got == want, "{name}: Start in {h} px rows");
        }
    }
}

#[test]
fn a_side_bar_too_narrow_for_starts_label_centres_its_picture_alone() {
    for (name, theme) in every_bar() {
        let shape = theme.taskbar_shape();
        if shape.orb {
            continue;
        }
        let whole = theme.metrics.start_button_width;
        for width in [shape.side_slot(&theme.metrics), whole * 3 / 5, whole] {
            let (got, l) = side_start(&theme, width);
            let mut bare = got.clone();
            match theme.look.style() {
                Some(s) => s.draw(
                    &mut bare,
                    Rect::new(0, 0, l.start.width, l.start.height),
                    crate::style::Part::StartButton,
                    crate::style::State::Normal,
                    1,
                ),
                None => bare.fill_rect(bare.bounds().inset(2), theme.colors.button_face),
            }
            let inked: Vec<i32> = (4..l.start.width - 4)
                .filter(|&x| (6..l.start.height - 6).any(|y| got.get(x, y) != bare.get(x, y)))
                .collect();
            let (a, b) = (inked[0], *inked.last().unwrap());
            let picture = b - a < 20;
            assert_eq!(picture, width < whole, "{name}: {width} px, ink {a} to {b}");
            if picture {
                let off = (a + b + 1 - l.start.width).abs();
                assert!(off <= 2, "{name}: {width} px, ink {a} to {b} centred");
            }
        }
    }
}

#[test]
fn a_side_bar_too_narrow_for_its_clock_shows_it_whole_in_smaller_text() {
    let clock = "10:58 PM";
    for (name, theme) in every_bar() {
        let theme = theme.with_text_size(200);
        let text = crate::text::TextRenderer::load(&theme.fonts);
        let size = theme.fonts.size_px;
        let (_, l) = side_start(&theme, 66);
        let w = l.width - 7;
        let px = super::super::clock_px(&text, clock, w, size);
        assert!(
            px < size && !text.cuts(clock, w, false, px),
            "{name}: {px} px"
        );
        let whole = text.measure(clock, false, size);
        assert_eq!(super::super::clock_px(&text, clock, whole, size), size);
    }
}
