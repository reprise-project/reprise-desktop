use super::*;

#[test]
fn the_chevron_leads_the_tray_one_cell_left_of_its_icons() {
    let m = Metrics::default();
    let shape = TaskbarShape {
        tray_arrow: None,
        ..TaskbarShape::CLASSIC
    };
    let bare = TaskbarLayout::compute(&m, &shape, 800, true, counts(0, 1, 2), 30);
    let with = TaskbarLayout::compute(
        &m,
        &shape,
        800,
        true,
        TaskbarCounts {
            chevron: true,
            ..counts(0, 1, 2)
        },
        30,
    );
    assert_eq!(bare.chevron, None);
    assert_eq!(with.tray, bare.tray);
    let c = with.chevron.unwrap();
    assert_eq!(c, Rect::new(bare.tray[0].x - 20, bare.tray[0].y, 16, 16));
    assert_eq!(with.notification.x, c.x - 4);
    assert_eq!(bare.tasks_limit() - with.tasks_limit(), 20);
    assert_eq!(with.hit(c.x + 8, c.y + 8), TaskbarHit::Chevron);
    assert_eq!(with.hit(with.tray[0].x + 3, 15), TaskbarHit::Tray(0));
    assert_eq!(with.scaled(2).chevron, Some(c.scaled(2)));
}

#[test]
fn with_every_item_hidden_the_chevron_sits_before_the_clock() {
    let m = Metrics::default();
    let counts = TaskbarCounts {
        chevron: true,
        ..counts(0, 1, 0)
    };
    let l = TaskbarLayout::compute(&m, &TaskbarShape::CLASSIC, 800, true, counts, 30);
    let c = l.chevron.unwrap();
    assert!(l.tray.is_empty());
    assert_eq!(c.right(), l.clock.x - 6);
    assert_eq!(l.tasks_limit(), c.x - 4);
}

#[test]
fn the_chevron_is_a_centred_up_triangle() {
    let mut c = Canvas::new(16, 16);
    let ink = Color::rgb(255, 255, 255);
    draw_chevron(&mut c, Rect::new(0, 0, 16, 16), ink, 1);
    let row = |y: i32| {
        (0..16)
            .filter(|&x| c.get(x, y) == ink.argb())
            .collect::<Vec<_>>()
    };
    assert!(row(5).is_empty());
    assert_eq!(row(6), vec![8]);
    assert_eq!(row(7), vec![7, 8, 9]);
    assert_eq!(row(8), (6..=10).collect::<Vec<_>>());
    assert_eq!(row(9), (5..=11).collect::<Vec<_>>());
    assert!(row(10).is_empty());
}

#[test]
fn the_chevron_is_a_button_only_when_laid_out() {
    let m = Metrics::default();
    let names = TaskbarNames {
        hidden_open: true,
        ..TaskbarNames::default()
    };
    let tree = |chevron| {
        let counts = TaskbarCounts {
            chevron,
            ..counts(0, 0, 0)
        };
        let shape = TaskbarShape {
            tray_arrow: None,
            ..TaskbarShape::CLASSIC
        };
        let l = TaskbarLayout::compute(&m, &shape, 800, true, counts, 30);
        let mut t = Tree::window("Taskbar", (l.width, l.height));
        access(&l, &names, &mut t, access::ROOT);
        t
    };
    let t = tree(true);
    let n = t.find(Role::Button, "Show hidden icons").unwrap();
    assert_eq!(t.get(n).unwrap().is_expanded(), Some(true));
    assert_eq!(t.get(n).unwrap().has_popup(), Some(HasPopup::Dialog));
    assert!(
        tree(false)
            .find(Role::Button, "Show hidden icons")
            .is_none()
    );
}

#[test]
fn an_open_run_lays_the_hidden_cells_between_the_arrow_and_the_icons() {
    let m = Metrics::default();
    let lay = |reveal| {
        TaskbarLayout::compute(
            &m,
            &TaskbarShape::CLASSIC,
            800,
            true,
            arrow_counts(2, 3, reveal),
            30,
        )
    };
    let shut = lay(0);
    let arrow = shut.chevron.unwrap();
    assert_eq!((shut.tray.len(), shut.tray_hidden), (2, 0));
    assert_eq!(reveal_width(&TaskbarShape::CLASSIC, 3), 60);
    let open = lay(60);
    assert_eq!(
        open.chevron.unwrap().x,
        arrow.x - 60,
        "the arrow leads the run"
    );
    assert_eq!(open.tray_hidden, 3);
    let first = arrow.right() + 1;
    assert_eq!(first, shut.tray[0].x);
    let xs: Vec<i32> = open.tray.iter().map(|r| r.x).collect();
    assert_eq!(
        xs,
        vec![first - 60, first - 40, first - 20, first, first + 20]
    );
    assert_eq!(
        open.notification.x,
        shut.notification.x - 60,
        "the well widens"
    );
    assert_eq!(
        open.tasks_end,
        shut.tasks_end - 60,
        "the task row gives way"
    );
}

#[test]
fn a_part_open_run_shows_only_whole_cells_and_moves_the_arrow_by_the_pixel() {
    let m = Metrics::default();
    let shut = TaskbarLayout::compute(
        &m,
        &TaskbarShape::CLASSIC,
        800,
        true,
        arrow_counts(2, 3, 0),
        30,
    );
    let half = TaskbarLayout::compute(
        &m,
        &TaskbarShape::CLASSIC,
        800,
        true,
        arrow_counts(2, 3, 30),
        30,
    );
    let arrow = shut.chevron.unwrap().x;
    assert_eq!(half.chevron.unwrap().x, arrow - 30);
    assert_eq!(half.tray_hidden, 1, "one whole cell in 30 px");
    assert_eq!(
        half.tray[0].x,
        shut.tray[0].x - 20,
        "the hidden cell nearest the icons comes out first"
    );
}

#[test]
fn an_open_run_never_reaches_the_clock_on_a_narrow_bar() {
    let m = Metrics::default();
    let lay = |reveal| {
        TaskbarLayout::compute(
            &m,
            &TaskbarShape::CLASSIC,
            240,
            true,
            arrow_counts(6, 8, reveal),
            30,
        )
    };
    let l = lay(160);
    assert!(l.chevron.unwrap().x >= l.band_x);
    for r in &l.tray {
        assert!(
            r.right() <= l.clock.x - 6,
            "cell at {} ends 6 px before the clock",
            r.x
        );
    }
    // Six shown cells already fill the row: the run of eight opens
    // none, and the row stays as it is shut.
    assert_eq!(l.tray_hidden, 0, "no room for a hidden cell");
    let shut = lay(0);
    assert_eq!((l.chevron, &l.tray), (shut.chevron, &shut.tray));
}

#[test]
fn only_classic_and_blue_have_a_tray_arrow() {
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    assert!(TaskbarShape::CLASSIC.tray_arrow.is_some());
    assert!(
        theme_for(Interface::Blue)
            .taskbar_shape()
            .tray_arrow
            .is_some()
    );
    assert!(
        theme_for(Interface::Glass)
            .taskbar_shape()
            .tray_arrow
            .is_none()
    );
}

#[test]
fn a_shape_without_an_arrow_ignores_the_reveal() {
    let m = Metrics::default();
    let mut shape = TaskbarShape::CLASSIC;
    shape.tray_arrow = None;
    let a = TaskbarLayout::compute(&m, &shape, 800, true, arrow_counts(2, 3, 0), 30);
    let b = TaskbarLayout::compute(&m, &shape, 800, true, arrow_counts(2, 3, 60), 30);
    assert_eq!(
        (a.chevron, a.tray.clone(), b.tray_hidden),
        (b.chevron, b.tray.clone(), 0)
    );
}

#[test]
fn a_classic_tray_arrow_is_a_cell_flush_in_the_well_1_px_before_the_first_icon() {
    let m = Metrics::default();
    let lay = |reveal| {
        TaskbarLayout::compute(
            &m,
            &TaskbarShape::CLASSIC,
            800,
            true,
            arrow_counts(2, 3, reveal),
            30,
        )
    };
    let (shut, open) = (lay(0), lay(60));
    let icon = shut.tray[0];
    let a = shut.chevron.unwrap();
    assert_eq!(a, Rect::new(icon.x - 17, icon.y - 1, 16, 18));
    assert_eq!(
        (shut.notification.x, shut.notification.y),
        (a.x - 1, a.y - 2),
        "the cell inside the well's frame: flush left, 1 px clear above"
    );
    assert_eq!(shut.notification.bottom(), a.bottom() + 2, "and below");
    let b = open.chevron.unwrap();
    assert_eq!(b, Rect::new(a.x - 60, a.y, 16, 18), "out by the whole run");
    assert_eq!(
        b.right() + 1,
        open.tray[0].x,
        "the first hidden icon 1 px after it"
    );
    assert_eq!(open.tray[3..], shut.tray[..], "the shown icons stay");
    assert_eq!(open.notification.x, b.x - 1);
}

#[test]
fn a_blue_tray_arrow_is_a_19_px_button_across_the_wells_left_edge() {
    use crate::interface::Interface;
    let blue = crate::interfaces::theme_for(Interface::Blue);
    let shape = blue.taskbar_shape();
    assert_eq!(reveal_width(&shape, 3), 54, "18 px a cell");
    let lay = |reveal| {
        TaskbarLayout::compute(
            &blue.metrics,
            &shape,
            800,
            true,
            arrow_counts(2, 3, reveal),
            30,
        )
    };
    let (shut, open) = (lay(0), lay(54));
    let icon = shut.tray[0];
    let a = shut.chevron.unwrap();
    assert_eq!(a, Rect::new(icon.x - 20, icon.y - 2, 19, 19));
    assert_eq!(
        shut.notification.x,
        a.x + 9,
        "the well's left edge on the button's middle column"
    );
    assert_eq!(shut.notification.x, icon.x - 11, "11 px before the icon");
    let b = open.chevron.unwrap();
    assert_eq!(b, Rect::new(a.x - 54, a.y, 19, 19));
    assert_eq!(b.right() + 1, open.tray[0].x);
    assert_eq!(open.tray[3..], shut.tray[..], "the shown icons stay");
    assert_eq!(open.notification.x, b.x + 9);
}

#[test]
fn a_classic_side_tray_arrow_spans_the_wells_top() {
    let shut = classic_column(Edge::Left, 60, arrow_counts(2, 3, 0), true);
    let open = classic_column(Edge::Left, 60, arrow_counts(2, 3, 1), true);
    for l in [&shut, &open] {
        let (a, well) = (l.chevron.unwrap(), l.notification);
        assert_eq!(
            a,
            Rect::new(well.x + 2, well.y + 1, well.width - 4, 16),
            "16 tall, flush under the well's frame, 1 px clear of its sides"
        );
        assert_eq!(l.tray[0].y, a.y + 17, "the first icon row 1 px under it");
    }
    assert_eq!(open.tray_hidden, 3);
    assert_eq!(
        open.tray[0].x, shut.tray[0].x,
        "the hidden cells lead the grid"
    );
}

#[test]
fn a_blue_side_tray_arrow_is_centred_on_the_wells_top_edge() {
    use crate::interface::Interface;
    let blue = crate::interfaces::theme_for(Interface::Blue);
    let lay = |edge, thickness| {
        let span = BarSpan {
            edge,
            length: 700,
            thickness,
        };
        TaskbarLayout::compute_on(
            &blue.metrics,
            &blue.taskbar_shape(),
            span,
            true,
            arrow_counts(2, 3, 0),
            ClockText::default(),
            Bands::default(),
        )
    };
    for (edge, t, x) in [
        (Edge::Left, 104, 41),
        (Edge::Left, 80, 29),
        (Edge::Right, 104, 44),
    ] {
        let l = lay(edge, t);
        let a = l.chevron.unwrap();
        assert_eq!(
            (a.x, a.width, a.height),
            (x, 19, 19),
            "{edge:?} at {t} px: centred across"
        );
        assert_eq!(
            l.notification.y,
            a.y + 8,
            "its middle row 1 px under the well's top edge"
        );
        assert_eq!(l.tray[0].y, a.y + 21, "the first icon row 2 px under it");
    }
}

#[test]
fn blue_row_tray_icons_sit_8_px_down_a_30_px_bar_and_the_arrow_6() {
    use crate::interface::Interface;
    let blue = crate::interfaces::theme_for(Interface::Blue);
    assert_eq!(blue.metrics.taskbar_height, 30);
    let l = TaskbarLayout::compute(
        &blue.metrics,
        &blue.taskbar_shape(),
        800,
        true,
        arrow_counts(2, 3, 0),
        30,
    );
    assert!(l.tray.iter().all(|r| r.y == 8), "{:?}", l.tray);
    assert_eq!(l.chevron.unwrap().y, 6);
}

#[test]
fn classic_side_tray_icons_start_4_px_inside_the_wells_frame() {
    let c = |hidden, reveal| TaskbarCounts {
        tray: 6,
        ..arrow_counts(6, hidden, reveal)
    };
    for (edge, frame) in [(Edge::Left, 2), (Edge::Right, 4)] {
        for counts in [c(0, 0), c(3, 1)] {
            let l = classic_column(edge, 104, counts, true);
            let well = l.notification;
            assert_eq!(well.x, frame, "{edge:?}: the well's frame column");
            assert_eq!(l.tray[0].x, frame + 5, "{edge:?}: 4 px inside the frame");
            let xs: Vec<i32> = l.tray.iter().map(|r| r.x).collect();
            assert_eq!(xs[..4], [0, 20, 40, 60].map(|d| frame + 5 + d), "{edge:?}");
            assert_eq!(xs[4], frame + 5, "{edge:?}: the fifth wraps");
            assert!(l.tray.iter().all(|r| r.right() <= well.right() - 5));
        }
    }
}

#[test]
fn with_no_shown_icon_an_open_run_ends_where_a_shown_icon_would() {
    use crate::interface::Interface;
    let blue = crate::interfaces::theme_for(Interface::Blue);
    let looks = [
        (Metrics::default(), TaskbarShape::CLASSIC),
        (blue.metrics.clone(), blue.taskbar_shape()),
    ];
    for (m, shape) in looks {
        let lay = |tray, hidden, reveal| {
            TaskbarLayout::compute(
                &m,
                &shape,
                800,
                true,
                arrow_counts(tray, hidden, reveal),
                30,
            )
        };
        let full = reveal_width(&shape, 2);
        let (shut, open) = (lay(0, 2, 0), lay(0, 2, full));
        let one = lay(1, 0, 0);
        assert_eq!(
            shut.chevron.unwrap().right(),
            shut.clock.x - 6,
            "shut, the arrow ends 6 px before the clock"
        );
        assert_eq!(
            open.tray.last(),
            one.tray.first(),
            "the nearest hidden cell where a lone shown icon sits"
        );
        let (a, w) = (open.chevron.unwrap(), shape.tray_arrow.unwrap());
        assert_eq!(a.right() + w.gap, open.tray[0].x, "the arrow leads the run");
    }
}

fn ink_rows(c: &Canvas, r: Rect, ink: Color) -> Vec<String> {
    (r.y..r.bottom())
        .map(|y| {
            (r.x..r.right())
                .map(|x| if c.get(x, y) == ink.argb() { '#' } else { '.' })
                .collect()
        })
        .collect()
}

fn glyph_at(rows: &[&str], x: usize, y: usize, w: usize, h: usize) -> Vec<String> {
    (0..h)
        .map(|j| {
            let mut line = vec!['.'; w];
            if let Some(row) = j.checked_sub(y).and_then(|k| rows.get(k)) {
                for (i, ch) in row.chars().enumerate() {
                    line[x + i] = ch;
                }
            }
            line.into_iter().collect()
        })
        .collect()
}

#[test]
fn the_tray_arrow_points_back_while_shut_and_on_while_open() {
    let ink = Color::rgb(0, 0, 0);
    let r = Rect::new(0, 0, 16, 18);
    for (open, rows) in [
        (
            false,
            ["..##..##", ".##..##.", "##..##..", ".##..##.", "..##..##"],
        ),
        (
            true,
            ["##..##..", ".##..##.", "..##..##", ".##..##.", "##..##.."],
        ),
    ] {
        let mut c = Canvas::new(16, 18);
        draw_tray_arrow(&mut c, r, ink, 1, open);
        assert_eq!(
            ink_rows(&c, r, ink),
            glyph_at(&rows, 4, 7, 16, 18),
            "open {open}: 8x5 at (4, 7)"
        );
    }
}

#[test]
fn the_side_tray_arrow_points_up_while_shut_and_down_while_open() {
    let ink = Color::rgb(0, 0, 0);
    let r = Rect::new(0, 0, 95, 16);
    let up = ["..#..", ".###.", "##.##", "#...#"];
    let down = ["#...#", "##.##", ".###.", "..#.."];
    for (open, rows, y) in [(false, up, 2), (true, down, 6)] {
        let mut c = Canvas::new(95, 16);
        draw_tray_arrow_side(&mut c, r, ink, 1, open);
        let twice: Vec<&str> = rows.iter().chain(&rows).copied().collect();
        assert_eq!(
            ink_rows(&c, r, ink),
            glyph_at(&twice, 45, y, 95, 16),
            "open {open}: 5x8 centred across, {y} px down"
        );
    }
}

#[test]
fn the_tray_arrows_double_at_scale_two() {
    let ink = Color::rgb(0, 0, 0);
    type Draw = fn(&mut Canvas, Rect, Color, i32, bool);
    let glyphs: [(Draw, i32, i32); 2] = [(draw_tray_arrow, 16, 18), (draw_tray_arrow_side, 95, 16)];
    for (draw, w, h) in glyphs {
        for open in [false, true] {
            let mut one = Canvas::new(w as u32, h as u32);
            draw(&mut one, Rect::new(0, 0, w, h), ink, 1, open);
            let mut two = Canvas::new(2 * w as u32, 2 * h as u32);
            draw(&mut two, Rect::new(0, 0, 2 * w, 2 * h), ink, 2, open);
            for y in 0..2 * h {
                for x in 0..2 * w {
                    assert_eq!(two.get(x, y), one.get(x / 2, y / 2), "({x}, {y})");
                }
            }
        }
    }
}

/// The mark grows with the arrow in whole px, doubled from 150% text, and stays centred.
#[test]
fn a_grown_tray_arrow_grows_its_mark_by_whole_px() {
    let ink = Color::rgb(0, 0, 0);
    for (g, s, q) in [
        (3, 1, 1),
        (7, 1, 2),
        (10, 1, 2),
        (14, 1, 2),
        (7, 2, 3),
        (14, 2, 4),
    ] {
        assert_eq!(mark_px((16 + g) * s, s), q, "{g} px at scale {s}");
        for (w, h, side) in [(16 + g, 18 + g, false), (95, 16 + g, true)] {
            let r = Rect::new(0, 0, w * s, h * s);
            let mut c = Canvas::new(r.width as u32, r.height as u32);
            match side {
                true => draw_tray_arrow_side(&mut c, r, ink, s, false),
                false => draw_tray_arrow(&mut c, r, ink, s, false),
            }
            let on: Vec<(i32, i32)> = (0..r.height)
                .flat_map(|y| (0..r.width).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) == ink.argb())
                .collect();
            let (x0, x1) = (on.iter().map(|p| p.0).min(), on.iter().map(|p| p.0).max());
            let (y0, y1) = (on.iter().map(|p| p.1).min(), on.iter().map(|p| p.1).max());
            let (x0, x1, y0, y1) = (x0.unwrap(), x1.unwrap() + 1, y0.unwrap(), y1.unwrap() + 1);
            let size = if side { (5 * q, 8 * q) } else { (8 * q, 5 * q) };
            assert_eq!((x1 - x0, y1 - y0), size, "side {side}: {g} px at scale {s}");
            assert!(
                (x0 + x1 - r.width).abs() <= 2 * s,
                "side {side}: {g} px at {s}"
            );
            let up = if side { 4 * s } else { 0 };
            assert!(
                (y0 + y1 + up - r.height).abs() <= 2 * s,
                "side {side}: {g} px at {s}"
            );
        }
    }
}

/// At every text size the arrow box is as much larger as the tray icons beside it, in a row and
/// down a column, clear of the icons, inside the bar, and takes a press over all of it.
#[test]
fn the_tray_arrow_grows_as_the_tray_icons_do_in_every_look() {
    use crate::interface::Interface;
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for edge in [Edge::Bottom, Edge::Left] {
            let lay = |pct: u32| {
                let t = crate::interfaces::theme_for(interface).with_text_size(pct);
                let shape = t.taskbar_shape();
                let thickness = match edge.is_side() {
                    true => shape.side_default(&t.metrics),
                    false => t.metrics.taskbar_height,
                };
                let span = BarSpan {
                    edge,
                    length: 1000,
                    thickness,
                };
                let counts = arrow_counts(2, 3, 0);
                let (clock, bands) = (ClockText::default(), Bands::default());
                let l =
                    TaskbarLayout::compute_on(&t.metrics, &shape, span, true, counts, clock, bands);
                (l, t)
            };
            let (one, _) = lay(100);
            let a = one.chevron.unwrap();
            for pct in [125, 150, 175, 200] {
                let (l, t) = lay(pct);
                let at = format!("{interface:?} {edge:?} at {pct}%");
                let (r, icon) = (l.chevron.unwrap(), l.tray[0]);
                let g = icon.width - one.tray[0].width;
                assert!(g > 0 && g == t.metrics.icon_grow, "{at}: {g}");
                assert_eq!(r.height, a.height + g, "{at}");
                if edge.is_side() {
                    let clear = !r.intersects(icon);
                    assert!(clear, "{at}: {r:?} {icon:?}");
                } else {
                    assert_eq!(r.width, a.width + g, "{at}");
                    assert_eq!(icon.x - r.right(), one.tray[0].x - a.right(), "{at}");
                }
                assert!(
                    r.x >= 0 && r.y >= 0 && r.bottom() <= l.height,
                    "{at}: {r:?}"
                );
                for (x, y) in [(r.x, r.y), (r.right() - 1, r.bottom() - 1)] {
                    assert_eq!(l.hit(x, y), TaskbarHit::Chevron, "{at}: ({x}, {y})");
                }
                if let Some(art) = t.look.style().and_then(|s| s.tray_arrow.as_ref()) {
                    assert_eq!(art.rest.width as i32, r.height, "{at}: drawn at its size");
                }
            }
        }
    }
}

#[test]
fn the_tray_arrow_is_a_button_reading_expanded_while_open() {
    let m = Metrics::default();
    let l = TaskbarLayout::compute(
        &m,
        &TaskbarShape::CLASSIC,
        800,
        true,
        arrow_counts(1, 2, 0),
        30,
    );
    for (open, name) in [(false, "Show hidden icons"), (true, "Hide inactive icons")] {
        let names = TaskbarNames {
            hidden_open: open,
            ..TaskbarNames::default()
        };
        let mut t = Tree::window("Taskbar", (l.width, l.height));
        access(&l, &names, &mut t, access::ROOT);
        let n = t.find(Role::Button, name).expect(name);
        let node = t.get(n).unwrap();
        assert_eq!(node.is_expanded(), Some(open), "{name}");
        assert_eq!(node.has_popup(), None, "{name}: it opens no popup");
    }
}

#[test]
fn a_column_too_short_for_its_tray_keeps_the_arrow_and_cells_off_the_clock() {
    use crate::interface::Interface;
    for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for len in (40..240).step_by(4) {
            for (tray, hidden, reveal) in [(12, 3, 0), (12, 3, 1), (2, 3, 1), (0, 3, 1)] {
                let c = arrow_counts(tray, hidden, reveal);
                let l = look_column(
                    interface,
                    Edge::Left,
                    (60, len),
                    c,
                    ClockText::default(),
                    Bands::default(),
                );
                for r in l.tray.iter().chain(&l.chevron) {
                    assert!(r.bottom() <= len, "{interface:?} {len} px long: {r:?}");
                    assert!(
                        l.clock.is_empty() || r.bottom() <= l.clock.y - 6,
                        "{interface:?} {len} px long, {tray} shown, {hidden} hidden, \
                         reveal {reveal}: {r:?} ends 6 px or more above the clock {:?}",
                        l.clock
                    );
                }
            }
        }
    }
    let l = look_column(
        Interface::Classic,
        Edge::Left,
        (60, 48),
        arrow_counts(2, 3, 0),
        ClockText::default(),
        Bands::default(),
    );
    assert_eq!(l.chevron, None, "no room for the arrow: it is left out");
}

#[test]
fn an_open_run_never_pushes_the_shown_cells_off_a_row() {
    let m = Metrics::default();
    let s = TaskbarShape::CLASSIC;
    let lay = |reveal| TaskbarLayout::compute(&m, &s, 400, true, arrow_counts(4, 30, reveal), 30);
    let l = lay(reveal_width(&s, 30));
    let shut = lay(0);
    assert_eq!(
        l.tray.len() - l.tray_hidden,
        4,
        "every shown cell stays on the bar"
    );
    assert_eq!(
        l.tray[l.tray_hidden..],
        shut.tray[..],
        "the shown cells stay put"
    );
    let arrow = l.chevron.unwrap();
    assert!(
        arrow.x >= l.band_x,
        "the arrow {arrow:?} stops at the bands' start {}",
        l.band_x
    );
    assert!(
        arrow.x < l.band_x + 20,
        "the run fills the room up to the bands' start: {arrow:?}"
    );
    assert!(l.tray_hidden < 30);
}

#[test]
fn a_capped_run_opens_fully_at_its_run_width() {
    let m = Metrics::default();
    let s = TaskbarShape::CLASSIC;
    let lay = |reveal| TaskbarLayout::compute(&m, &s, 400, true, arrow_counts(4, 30, reveal), 30);
    let full = lay(reveal_width(&s, 30));
    let run = lay(0).run_width;
    assert!(run > 0 && run < reveal_width(&s, 30), "capped: {run}");
    assert_eq!(full.run_width, run, "the cap does not move with the run");
    assert_eq!(run, reveal_width(&s, full.tray_hidden));
    let at = lay(run);
    assert_eq!((at.chevron, &at.tray), (full.chevron, &full.tray));
    assert_eq!(lay(run - 1).tray_hidden, full.tray_hidden - 1);
}

fn tools_and_arrow(hidden: usize, reveal: i32) -> TaskbarCounts {
    TaskbarCounts {
        quick: 3,
        pager: 4,
        tasks: 2,
        ..arrow_counts(4, hidden, reveal)
    }
}

/// The tools band's rects end before `arrow` on the bar's long axis.
fn clear_of_tools(l: &TaskbarLayout, arrow: Rect, side: bool) -> bool {
    (l.quick.iter().chain(&l.pager)).all(|r| {
        if side {
            r.bottom() <= arrow.y
        } else {
            r.right() <= arrow.x
        }
    })
}

#[test]
fn a_capped_run_leaves_its_arrow_clear_of_the_tools_band() {
    let m = Metrics::default();
    let s = TaskbarShape::CLASSIC;
    for locked in [true, false] {
        for tasks_first in [false, true] {
            let bands = Bands {
                tasks_first,
                first_width: None,
            };
            let lay = |reveal| {
                let span = BarSpan {
                    edge: Edge::Bottom,
                    length: 800,
                    thickness: m.taskbar_height,
                };
                let clock = ClockText { time: 30, date: 30 };
                TaskbarLayout::compute_on(
                    &m,
                    &s,
                    span,
                    locked,
                    tools_and_arrow(60, reveal),
                    clock,
                    bands,
                )
            };
            let open = lay(reveal_width(&s, 60));
            let arrow = open.chevron.unwrap();
            assert!(open.tray_hidden > 0, "the run still opens");
            assert!(
                clear_of_tools(&open, arrow, false),
                "locked {locked}, tasks first {tasks_first}: arrow {arrow:?} under {:?} {:?}",
                open.quick,
                open.pager
            );
            assert_eq!(open.run_width, reveal_width(&s, open.tray_hidden));
        }
    }
}

#[test]
fn a_capped_column_run_leaves_its_arrow_clear_of_the_tools_band() {
    let open = classic_column(Edge::Left, 60, tools_and_arrow(60, 1), true);
    let arrow = open.chevron.unwrap();
    assert!(open.tray_hidden > 0, "the run still opens");
    assert!(
        clear_of_tools(&open, arrow, true),
        "arrow {arrow:?} under {:?} {:?}",
        open.quick,
        open.pager
    );
}

#[test]
fn a_shut_columns_run_width_is_what_its_open_run_shows() {
    let shut = classic_column(Edge::Left, 60, arrow_counts(4, 60, 0), true);
    let open = classic_column(Edge::Left, 60, arrow_counts(4, 60, 1), true);
    assert_eq!(shut.tray_hidden, 0);
    assert_eq!(
        shut.run_width,
        reveal_width(&TaskbarShape::CLASSIC, open.tray_hidden)
    );
    assert!(open.tray_hidden > 0 && open.tray_hidden < 60);
}

#[test]
fn an_open_run_never_pushes_the_shown_cells_off_a_column() {
    let l = classic_column(Edge::Left, 60, arrow_counts(4, 60, 1), true);
    let shut = classic_column(Edge::Left, 60, arrow_counts(4, 60, 0), true);
    assert!(l.tray_hidden > 0 && l.tray_hidden < 60);
    assert_eq!(
        l.tray.len() - l.tray_hidden,
        4,
        "every shown cell stays on the bar"
    );
    let last = |l: &TaskbarLayout| *l.tray.last().unwrap();
    assert!(last(&l).bottom() <= l.clock.y - 6);
    assert_eq!(last(&l).y, last(&shut).y, "the grid still ends at the foot");
}

#[test]
fn revealed_counts_the_whole_cells_inside_the_run() {
    let s = TaskbarShape::CLASSIC;
    assert_eq!(revealed(&s, 3, -5), 0, "a negative run shows none");
    assert_eq!(revealed(&s, 3, 19), 0, "a cell shows once it is whole");
    assert_eq!(revealed(&s, 3, 20), 1);
    assert_eq!(revealed(&s, 3, 59), 2);
    assert_eq!(revealed(&s, 3, 60), 3);
    assert_eq!(revealed(&s, 3, 500), 3, "never more than are hidden");
    assert_eq!(revealed(&s, 0, 60), 0);
}

fn tray_icon(pixels: &[u32]) -> Canvas {
    let mut c = Canvas::new(pixels.len() as u32, 1);
    c.pixels.copy_from_slice(pixels);
    c
}

#[test]
fn a_one_grey_tray_icon_at_any_coverage_takes_the_ink_and_a_coloured_one_keeps_its_own() {
    let ink = Color::rgb(0x10, 0x20, 0x30);
    let half = |argb: u32| crate::icon::premultiply(0x8000_0000 | argb);
    let drawn = |icon: &Canvas| {
        let mut c = Canvas::new(icon.width, 1);
        c.fill_rect(
            Rect::new(0, 0, icon.width as i32, 1),
            Color::rgb(0x80, 0x80, 0x80),
        );
        draw_bar_icon(&mut c, 0, 0, icon, ink);
        c.pixels
    };
    let white = tray_icon(&[0xFFFF_FFFF, half(0xFF_FFFF), 0x1000_0000, 0]);
    let got = drawn(&white);
    assert_eq!(got[0], ink.argb(), "a covered pixel is the ink");
    assert_eq!(
        got[1], 0xFF47_4F57,
        "a half-covered one is the ink half over the bar"
    );
    let coloured = tray_icon(&[0xFFFF_FFFF, 0xFFC8_2828]);
    assert_eq!(
        drawn(&coloured),
        coloured.pixels,
        "a colour icon is drawn as it is"
    );
    let two_greys = tray_icon(&[0xFFFF_FFFF, 0xFF00_0000]);
    assert_eq!(
        drawn(&two_greys),
        two_greys.pixels,
        "two greys are a picture"
    );
}

#[test]
fn a_badged_glyph_takes_the_ink_under_a_badge_in_its_own_colours_at_its_bottom_right() {
    let ink = Color::rgb(0xFF, 0xFF, 0xFF);
    let grey = 0xFF55_5555;
    let red = 0xFFC8_2828;
    let tray = TrayIcon {
        icon: Canvas::from_pixels(4, 4, vec![grey; 16]),
        badge: Some(Canvas::from_pixels(2, 2, vec![red; 4])),
    };
    let mut c = Canvas::new(6, 6);
    c.fill_rect(Rect::new(0, 0, 6, 6), Color::rgb(0x1C, 0x24, 0x30));
    draw_tray_icon(&mut c, 1, 1, &tray, ink);
    assert_eq!(c.get(1, 1), ink.argb(), "the glyph is inked");
    assert_eq!(c.get(2, 2), ink.argb(), "up to the badge");
    assert_eq!(c.get(3, 3), red, "the badge keeps its colour");
    assert_eq!(c.get(4, 4), red, "in the icon's bottom right corner");
    assert_ne!(c.get(5, 5), red, "and no further");
}

#[test]
fn tray_quick_launch_and_pager_cells_grow_with_the_bar_icons() {
    let theme = crate::theme::Theme::default().with_text_size(200);
    let shape = theme.taskbar_shape();
    let (icon, grow) = (theme.icon_size(), theme.metrics.icon_grow);
    assert_eq!((icon, grow), (29, 13));
    let c = TaskbarCounts {
        pager: 2,
        ..counts(3, 1, 2)
    };
    let l = TaskbarLayout::compute(&theme.metrics, &shape, 1200, true, c, 60);
    let (top, h) = l.row;
    for r in &l.tray {
        assert_eq!((r.width, r.height), (icon, icon));
        assert!(r.y >= top && r.bottom() <= top + h, "{r:?} inside the row");
    }
    assert_eq!(l.tray[1].x - l.tray[0].x, icon + shape.tray_gap);
    for r in l.quick.iter().chain(&l.pager) {
        assert_eq!(r.width, QUICK_W + grow);
    }

    let span = BarSpan {
        edge: Edge::Left,
        length: 800,
        thickness: 120,
    };
    let side = TaskbarLayout::compute_on(
        &theme.metrics,
        &shape,
        span,
        true,
        c,
        ClockText::default(),
        Bands::default(),
    );
    for r in side.quick.iter().chain(&side.pager) {
        assert_eq!((r.width, r.height), (QUICK_W + grow, QUICK_W + grow));
    }
    for r in &side.tray {
        assert_eq!((r.width, r.height), (icon, icon));
    }
}

#[test]
fn a_clock_turned_off_leaves_the_tray_at_the_bars_end() {
    use crate::interface::Interface;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(i);
        let (m, shape) = (&theme.metrics, theme.taskbar_shape());
        let span = BarSpan {
            edge: Edge::Bottom,
            length: 800,
            thickness: m.taskbar_height,
        };
        let lay = |c: TaskbarCounts, off: bool| {
            let clock = (!off).then_some(ClockText { time: 30, date: 0 });
            TaskbarLayout::compute_on(m, &shape, span, true, c, clock, Bands::default())
        };
        let on = lay(counts(0, 1, 2), false);
        let off = lay(counts(0, 1, 2), true);
        assert!(off.clock.is_empty(), "{i:?}: no clock");
        let end = 800 - shape.clock.right;
        assert_eq!(off.clock.x, end, "{i:?}");
        let well_end = if shape.well_full_height { 800 } else { end };
        assert_eq!(off.notification.right(), well_end, "{i:?}");
        let last = off.tray.last().map_or(0, |r| r.right());
        assert_eq!(last, well_end - shape.well_lead, "{i:?}: the last cell");
        assert!(off.tray[0].x > on.tray[0].x, "{i:?}: the icons move right");
        assert_eq!(
            off.tray[0].x - off.notification.x,
            off.notification.right() - last,
            "{i:?}: as much well past the last cell as before the first"
        );
        assert_eq!(off.clock_lines, None, "{i:?}");
        assert_eq!(
            off.hit(last + 1, span.thickness / 2),
            TaskbarHit::Nothing,
            "{i:?}: past the last cell"
        );
        assert!(
            !crate::taskbarfocus::items(&off).contains(&TaskbarHit::Clock),
            "{i:?}"
        );
        let bare = lay(counts(0, 1, 0), true);
        assert!(bare.notification.is_empty(), "{i:?}: no well round nothing");
    }
}

#[test]
fn a_side_bar_without_its_clock_lays_the_tray_grid_down_to_its_foot() {
    use crate::interface::Interface;
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let theme = crate::interfaces::theme_for(i);
        let (m, shape) = (&theme.metrics, theme.taskbar_shape());
        let span = BarSpan {
            edge: Edge::Left,
            length: 600,
            thickness: 60,
        };
        let lay = |off: bool| {
            let clock = (!off).then_some(ClockText { time: 30, date: 0 });
            let c = counts(0, 1, 2);
            TaskbarLayout::compute_on(m, &shape, span, true, c, clock, Bands::default())
        };
        let (on, off) = (lay(false), lay(true));
        assert!(off.clock.is_empty() && !on.clock.is_empty(), "{i:?}");
        let foot = |l: &TaskbarLayout| l.tray.iter().map(|r| r.bottom()).max().unwrap();
        assert!(foot(&off) > foot(&on), "{i:?}: the grid moves down");
        let well = off.notification;
        assert_eq!(
            off.tray[0].y - well.y,
            well.bottom() - foot(&off),
            "{i:?}: as much well under the last row as over the first"
        );
        assert_eq!(off.tray[0].y - well.y, shape.well_lead, "{i:?}");
    }
}

#[test]
fn a_bar_without_its_clock_draws_its_well_round_the_tray_alone() {
    use crate::interface::Interface;
    use crate::text::TextRenderer;
    crate::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(i);
        let shape = base.taskbar_shape();
        let span = BarSpan {
            edge: Edge::Bottom,
            length: 400,
            thickness: base.metrics.taskbar_height,
        };
        let counts = TaskbarCounts {
            tray: 2,
            ..TaskbarCounts::default()
        };
        let state = TaskbarState {
            tray_icons: vec![None, None],
            ..TaskbarState::default()
        };
        for sc in [1, 2] {
            let draw = |clock: Option<ClockText>| {
                let l = TaskbarLayout::compute_on(
                    &base.metrics,
                    &shape,
                    span,
                    true,
                    counts,
                    clock,
                    Bands::default(),
                )
                .scaled(sc);
                let theme = base.scaled(sc);
                let text = TextRenderer::load(&theme.fonts);
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                crate::look::draw_taskbar(&mut c, &theme, &text, &text, &l, &state);
                let end = Rect::new(l.width - 120 * sc, 0, 120 * sc, l.height);
                c.copy_rect(end)
            };
            let off = draw(None);
            let on = draw(Some(ClockText { time: 30, date: 0 }));
            assert_ne!(
                crate::pins::fnv(&off),
                crate::pins::fnv(&on),
                "{i:?} s{sc}: the well ends where the clock was"
            );
            got.push((format!("{i:?} s{sc}"), crate::pins::fnv(&off)));
            let side = BarSpan {
                edge: Edge::Left,
                length: 400,
                thickness: 60,
            };
            let l = TaskbarLayout::compute_on(
                &base.metrics,
                &shape,
                side,
                true,
                counts,
                None,
                Bands::default(),
            )
            .scaled(sc);
            let theme = base.scaled(sc);
            let text = TextRenderer::load(&theme.fonts);
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            crate::look::draw_taskbar(&mut c, &theme, &text, &text, &l, &state);
            let foot = c.copy_rect(Rect::new(0, l.height - 120 * sc, l.width, 120 * sc));
            got.push((format!("{i:?} side s{sc}"), crate::pins::fnv(&foot)));
        }
    }
    crate::pins::check("taskbar_clock_off", &got);
}

#[test]
fn a_dragged_tray_icon_drops_into_the_gap_nearest_the_pointer_on_its_row() {
    let l = TaskbarLayout::compute(
        &Metrics::default(),
        &TaskbarShape::CLASSIC,
        800,
        true,
        counts(0, 1, 4),
        30,
    );
    let mid = |i: usize| (l.tray[i].x + l.tray[i].width / 2, l.tray[i].y + 4);
    let items = 1..4;
    for i in 1..4 {
        let (x, y) = mid(i);
        assert_eq!(l.tray_gap(x - 1, y, items.clone()), Some(i), "left of {i}");
        assert_eq!(l.tray_gap(x, y, items.clone()), Some(i + 1), "right of {i}");
    }
    let (first, last) = (l.tray[1], l.tray[3]);
    let half = last.width / 2;
    assert_eq!(l.tray_gap(first.x - half, 0, items.clone()), Some(1));
    assert_eq!(
        l.tray_gap(first.x - half - 1, 0, items.clone()),
        None,
        "cell 0 is no item"
    );
    assert_eq!(
        l.tray_gap(last.right() + half - 1, 0, items.clone()),
        Some(4)
    );
    assert_eq!(l.tray_gap(last.right() + half, 0, items.clone()), None);
    assert_eq!(
        l.tray_gap(first.x, l.height, items.clone()),
        None,
        "below the bar"
    );
    assert_eq!(l.tray_gap(first.x, 0, 4..4), None, "no item");
}

#[test]
fn a_side_bars_tray_grid_drops_into_the_row_under_the_pointer() {
    let span = BarSpan {
        edge: Edge::Left,
        length: 800,
        thickness: 60,
    };
    let l = TaskbarLayout::compute_on(
        &Metrics::default(),
        &TaskbarShape::CLASSIC,
        span,
        true,
        counts(0, 1, 5),
        ClockText::default(),
        Bands::default(),
    );
    let second = (1..5)
        .find(|&i| l.tray[i].y > l.tray[0].y)
        .expect("two rows");
    let r = l.tray[second];
    assert_eq!(l.tray_gap(r.x + 1, r.y + 1, 0..5), Some(second));
    let above = l.tray[second - 1];
    assert_eq!(
        l.tray_gap(above.right() + 1, above.y + 1, 0..5),
        Some(second),
        "the end of the row above"
    );
}

/// A bottom bar of `i` at scale `sc` with four tray icons, the first dragged to the gap before
/// the fourth; the bar and the tray's rect.
fn tray_drag_bar(i: crate::interface::Interface, sc: i32, drag: bool) -> (Canvas, Rect) {
    use crate::text::TextRenderer;
    let base = crate::interfaces::theme_for(i);
    let l = TaskbarLayout::compute(
        &base.metrics,
        &base.taskbar_shape(),
        400,
        true,
        counts(0, 0, 4),
        48,
    );
    let (theme, l) = (base.scaled(sc), l.scaled(sc));
    let text = TextRenderer::load(&theme.fonts);
    let start = match theme.look.style() {
        Some(s) => TextRenderer::load(&s.start_text.font()),
        None => TextRenderer::load(&theme.fonts),
    };
    let px = l.tray[0].width;
    let colours = [(200, 40, 40), (40, 160, 40), (40, 40, 200), (200, 160, 0)];
    let st = TaskbarState {
        tray_icons: (colours.iter())
            .map(|&(r, g, b)| {
                let mut c = Canvas::new(px as u32, px as u32);
                c.fill_rect(
                    Rect::new(2 * sc, 2 * sc, px - 4 * sc, px - 4 * sc),
                    Color::rgb(r, g, b),
                );
                Some(Arc::new(TrayIcon::from(c)))
            })
            .collect(),
        tray_drag: drag.then_some(TrayDrag {
            cell: Some(0),
            gap: Some(3),
        }),
        ..TaskbarState::default()
    };
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    crate::look::draw_taskbar(&mut c, &theme, &text, &start, &l, &st);
    let first = l.tray[0];
    let row = l.tray.iter().fold(first, |u, r| u.union(r));
    (
        c,
        Rect::new(row.x - 4 * sc, 0, row.width + 8 * sc, l.height),
    )
}

#[test]
fn a_dragged_tray_icon_dims_and_a_line_in_the_bar_ink_marks_its_gap_in_every_interface() {
    use crate::interface::Interface;
    crate::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        for sc in [1, 2] {
            let (bare, _) = tray_drag_bar(i, sc, false);
            let (c, row) = tray_drag_bar(i, sc, true);
            let base = crate::interfaces::theme_for(i);
            let ink = match base.scaled(sc).look.style() {
                Some(s) => s.bar_text,
                None => base.colors.button_text,
            };
            let l = TaskbarLayout::compute(
                &base.metrics,
                &base.taskbar_shape(),
                400,
                true,
                counts(0, 0, 4),
                48,
            )
            .scaled(sc);
            let line = crate::taskbar::draw::tray_drop_line(&l.tray, 3, sc).expect("a line");
            assert_eq!(line.width, 2 * sc, "{i:?} s{sc}");
            assert!(
                line.x >= l.tray[2].right() && line.right() <= l.tray[3].x,
                "{i:?} s{sc}: {line:?} in the gap"
            );
            for y in line.y..line.bottom() {
                for x in line.x..line.right() {
                    assert_eq!(c.get(x, y), ink.argb(), "{i:?} s{sc} ({x}, {y})");
                }
            }
            let mid = (
                l.tray[0].x + l.tray[0].width / 2,
                l.tray[0].y + l.tray[0].height / 2,
            );
            let (dim, whole) = (c.get(mid.0, mid.1), bare.get(mid.0, mid.1));
            assert_ne!(dim, whole, "{i:?} s{sc}: the dragged icon dims");
            let m = (l.tray[1].x + l.tray[1].width / 2, mid.1);
            assert_eq!(
                c.get(m.0, m.1),
                bare.get(m.0, m.1),
                "{i:?} s{sc}: the others stay"
            );
            got.push((format!("{i:?} s{sc}"), crate::pins::fnv_in(&c, row)));
        }
    }
    crate::pins::check("taskbar_tray_drag", &got);
}

#[test]
fn a_drag_offers_its_chevron_or_arrow_held_before_the_row_and_moves_nothing_else() {
    use crate::interface::Interface;
    use crate::text::TextRenderer;
    crate::pins::fonts();
    let mut got = Vec::new();
    for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
        let base = crate::interfaces::theme_for(i);
        let shape = base.taskbar_shape();
        for edge in [Edge::Bottom, Edge::Left] {
            let span = match edge {
                Edge::Bottom => BarSpan {
                    edge,
                    length: 500,
                    thickness: base.metrics.taskbar_height,
                },
                _ => BarSpan {
                    edge,
                    length: 400,
                    thickness: 60,
                },
            };
            let lay = |tasks, chevron, hide_offer| {
                let counts = TaskbarCounts {
                    tasks,
                    tray: 3,
                    chevron,
                    hide_offer,
                    ..TaskbarCounts::default()
                };
                let clock = ClockText { time: 30, date: 0 };
                TaskbarLayout::compute_on(
                    &base.metrics,
                    &shape,
                    span,
                    true,
                    counts,
                    clock,
                    Bands::default(),
                )
            };
            let (rest, offered) = (lay(3, false, false), lay(3, false, true));
            let cell = offered.chevron.expect("the ^ cell or arrow");
            assert_eq!(
                TaskbarLayout {
                    chevron: None,
                    ..offered.clone()
                },
                rest,
                "{i:?} {edge:?}: the icons, the task band, the well and the clock stay put"
            );
            assert!(
                offered.tray.iter().all(|r| !r.intersects(cell)),
                "{i:?} {edge:?}: clear of the icons"
            );
            let first = offered.tray[0];
            if edge == Edge::Bottom {
                assert!(cell.right() <= first.x, "{i:?}: left of the row");
            } else {
                assert!(cell.bottom() <= first.y, "{i:?}: ahead of the grid");
            }
            if edge == Edge::Bottom || shape.tray_arrow.is_some() {
                assert_eq!(
                    Some(cell),
                    lay(3, true, false).chevron,
                    "{i:?} {edge:?}: where a hidden item lays it"
                );
            }
            let (fx, fy) = (first.x + first.width / 2, first.y + first.height / 2);
            let short = match edge {
                Edge::Bottom => (fx - 5, fy),
                _ => (fx, fy - 5),
            };
            assert_eq!(
                offered.hit(short.0, short.1),
                TaskbarHit::Tray(0),
                "{i:?} {edge:?}: a short drag toward the row's start stays on the first icon"
            );
            let (cx, cy) = (cell.x + cell.width / 2, cell.y + cell.height / 2);
            assert_eq!(offered.hit(cx, cy), TaskbarHit::Chevron, "{i:?} {edge:?}");

            let state = TaskbarState {
                tray_icons: vec![None, None, None],
                tray_drag: Some(TrayDrag {
                    cell: Some(0),
                    gap: None,
                }),
                chevron: PopupCell {
                    held: true,
                    ..PopupCell::default()
                },
                ..TaskbarState::default()
            };
            let drawn = lay(0, false, true);
            for sc in [1, 2] {
                let l = drawn.scaled(sc);
                let theme = base.scaled(sc);
                let text = TextRenderer::load(&theme.fonts);
                let mut c = Canvas::new(l.width as u32, l.height as u32);
                crate::look::draw_taskbar(&mut c, &theme, &text, &text, &l, &state);
                let end = match edge {
                    Edge::Bottom => Rect::new(l.width - 160 * sc, 0, 160 * sc, l.height),
                    _ => Rect::new(0, l.height - 160 * sc, l.width, 160 * sc),
                };
                let key = format!("{i:?} {edge:?} s{sc}");
                got.push((key, crate::pins::fnv(&c.copy_rect(end))));
            }
            if edge == Edge::Bottom {
                let full = lay(12, false, true);
                let cell = full.chevron.expect("the ^ cell or arrow");
                let last = *full.tasks.last().expect("a task button");
                assert!(
                    cell.x < full.tasks_limit(),
                    "{i:?}: over the full task band's end"
                );
                let state = TaskbarState {
                    tasks: (0..12)
                        .map(|k| TaskEntry {
                            title: format!("Window {k}"),
                            active: false,
                            attention: Default::default(),
                            icon: None,
                            glow: None,
                            keep: 0,
                        })
                        .collect(),
                    ..state
                };
                let text = TextRenderer::load(&base.fonts);
                let mut c = Canvas::new(full.width as u32, full.height as u32);
                crate::look::draw_taskbar(&mut c, &base, &text, &text, &full, &state);
                let end = Rect::new(last.x, 0, full.width - last.x, full.height);
                let key = format!("{i:?} {edge:?} full band s1");
                got.push((key, crate::pins::fnv(&c.copy_rect(end))));
            }
        }
    }
    crate::pins::check("taskbar_tray_drag_chevron", &got);
}

#[test]
fn an_empty_rows_drop_line_stands_past_its_chevron_or_arrow() {
    use crate::interface::Interface;
    use crate::text::TextRenderer;
    crate::pins::fonts();
    for (i, edge) in [
        (Interface::Glass, Edge::Bottom),
        (Interface::Glass, Edge::Left),
        (Interface::Classic, Edge::Bottom),
    ] {
        let base = crate::interfaces::theme_for(i);
        let thickness = match edge {
            Edge::Bottom => base.metrics.taskbar_height,
            _ => 60,
        };
        let span = BarSpan {
            edge,
            length: 400,
            thickness,
        };
        let counts = TaskbarCounts {
            chevron: true,
            hidden: 1,
            ..TaskbarCounts::default()
        };
        let clock = ClockText { time: 30, date: 0 };
        let l = TaskbarLayout::compute_on(
            &base.metrics,
            &base.taskbar_shape(),
            span,
            true,
            counts,
            clock,
            Bands::default(),
        );
        assert!(l.tray.is_empty(), "{i:?} {edge:?}");
        let chevron = l.chevron.expect("the ^ cell or arrow");
        let state = TaskbarState {
            tray_drag: Some(TrayDrag {
                cell: None,
                gap: Some(0),
            }),
            ..TaskbarState::default()
        };
        let theme = base.scaled(1);
        let ink = match theme.look.style() {
            Some(s) => s.bar_text,
            None => base.colors.button_text,
        };
        let text = TextRenderer::load(&theme.fonts);
        let mut c = Canvas::new(l.width as u32, l.height as u32);
        crate::look::draw_taskbar(&mut c, &theme, &text, &text, &l, &state);
        let line = crate::taskbar::draw::tray_drop_line(&[chevron], 1, 1).expect("a line");
        assert!(line.x >= chevron.right(), "{i:?} {edge:?}: past it");
        assert!(l.notification.contains(line.x, line.y), "{i:?} {edge:?}");
        for y in line.y..line.bottom() {
            for x in line.x..line.right() {
                assert_eq!(c.get(x, y), ink.argb(), "{i:?} {edge:?} ({x}, {y})");
            }
        }
    }
}
