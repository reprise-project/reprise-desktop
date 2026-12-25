use super::*;

fn clock_rows(c: &Canvas, bare: &Canvas, k: Rect) -> Vec<i32> {
    (k.y..k.bottom()).filter(|&y| (k.x..k.right()).any(|x| c.get(x, y) != bare.get(x, y))).collect()
}

#[test]
fn a_glass_start_is_the_orb_in_any_colour_and_intensity() {
    let other = crate::glass::Settings {
        color: crate::theme::Color::rgb(206, 15, 15),
        intensity: 80,
        ..crate::glass::Settings::default()
    };
    let s = crate::glass::style(&other);
    assert!(s.taskbar.orb, "an orb at intensity 80");
    let (c, _) = glass_bar_in(&s, 40, "", None);
    let (d, _) = glass_bar("", None);
    assert_ne!(c.get(26, 25), d.get(26, 25), "the orb takes the glass colour");
    assert_ne!(c.get(200, 20), d.get(200, 20), "the bar's glass does not");
}

/// The rows the clock inks, the time over the date when there are two lines.
fn grown_clock_rows(pct: u32, height: i32) -> (Vec<i32>, TaskbarLayout) {
    let theme = theme_for(Interface::Glass).with_text_size(pct);
    let s = theme.look.style().unwrap();
    let metrics = crate::theme::Metrics { taskbar_height: height, ..theme.metrics.clone() };
    let counts = TaskbarCounts::default();
    let l = TaskbarLayout::compute(&metrics, &theme.taskbar_shape(), 1920, true, counts, 120);
    let text = TextRenderer::load(&theme.fonts);
    let start = TextRenderer::load(&s.start_text.font());
    let draw = |clock: &str| {
        let st = TaskbarState { clock: clock.into(), ..state_with_tasks(&[]) };
        let mut c = Canvas::new(1920, height as u32);
        draw_taskbar(&mut c, s, &theme, &text, &start, &l, &st);
        c
    };
    let clock = if l.clock_lines.is_some() { "12:34\n27.09.2026" } else { "12:34" };
    let (bare, c) = (draw(""), draw(clock));
    (clock_rows(&c, &bare, l.clock), l)
}

#[test]
fn a_clock_whose_two_lines_outgrow_the_bar_keeps_to_one() {
    let g = theme_for(Interface::Glass).with_text_size(200).line_growth();
    assert!(g > 0, "200% text grows a line");
    let short = 28 + g;
    let (rows, l) = grown_clock_rows(200, short);
    assert_eq!(l.clock_lines, None, "two 200% lines need more than {short} px");
    let (top, bottom) = (rows[0], *rows.last().unwrap());
    assert!(
        top >= 2 && bottom < short - 2,
        "the time stays inside the bar: rows {top}..={bottom} of {short}"
    );

    let tall = 40 + 2 * g;
    let (rows, l) = grown_clock_rows(200, tall);
    let lines = l.clock_lines.expect("two lines on a bar that holds both");
    assert_eq!(lines.height, tall);
    assert!(rows[0] >= 2 && *rows.last().unwrap() < tall - 2, "{rows:?}");
    assert!(
        rows.windows(2).any(|w| w[1] > w[0] + 1),
        "a blank row parts the time from the date: {rows:?}"
    );
}

#[test]
fn the_default_glass_bar_sets_the_time_over_the_date_at_150_and_200_percent() {
    let mut got = Vec::new();
    for pct in [150, 200] {
        let base = theme_for(Interface::Glass).with_text_size_own_bar(pct);
        let shape = base.taskbar_shape();
        let h = base.metrics.taskbar_height;
        let clock = "12:34\n27.09.2026";
        let face = TextRenderer::load(&base.fonts);
        let wide = face.measure("27.09.2026", false, base.fonts.size_px);
        let counts = TaskbarCounts { tasks: 2, ..TaskbarCounts::default() };
        let l = TaskbarLayout::compute(&base.metrics, &shape, 800, true, counts, wide);
        assert!(l.clock_lines.is_some(), "{pct}%: two lines on {h} px");
        for d in [1, 2] {
            let theme = base.scaled(d);
            let s = theme.look.style().unwrap();
            let text = TextRenderer::load(&theme.fonts);
            let start = TextRenderer::load(&s.start_text.font());
            let mut st = state_with_tasks(&["Notepad", "Paint"]);
            st.tasks[0].active = true;
            st.clock = clock.into();
            let mut c = Canvas::new(800 * d as u32, (h * d) as u32);
            draw_taskbar(&mut c, s, &theme, &text, &start, &l.scaled(d), &st);
            got.push((format!("{pct} {d}"), crate::pins::fnv(&c)));
        }
    }
    crate::pins::check("glass/taskbar_grown", &got);
}

#[test]
fn an_unlocked_glass_bars_grips_stand_out_from_the_bar_beside_them() {
    use crate::taskbar::{Bands, BarSpan, ClockText};
    let text = TextRenderer::load(&FontConfig::default());
    for small in [false, true] {
        let mut theme = theme_for(Interface::Glass);
        if small {
            crate::interfaces::small_bar(&mut theme, &Default::default());
        }
        let s = theme.look.style().unwrap();
        let start = TextRenderer::load(&s.start_text.font());
        for edge in [Edge::Bottom, Edge::Left] {
            let span = BarSpan {
                edge,
                length: if edge.is_side() { 600 } else { 800 },
                thickness: if edge.is_side() {
                    s.taskbar.side_default(&theme.metrics)
                } else {
                    theme.metrics.taskbar_height
                },
            };
            let counts = TaskbarCounts { quick: 2, tasks: 1, ..TaskbarCounts::default() };
            let l = TaskbarLayout::compute_on(
                &theme.metrics,
                &s.taskbar,
                span,
                false,
                counts,
                ClockText::default(),
                Bands::default(),
            );
            let mut c = Canvas::new(l.width as u32, l.height as u32);
            let st = state_with_tasks(&[""]);
            draw_taskbar(&mut c, s, &theme, &text, &start, &l, &st);
            assert_eq!(l.grips.len(), 2, "small {small} {edge:?}: two bands");
            for (i, g) in l.grips.iter().enumerate() {
                let shows = |a: u32, b: u32| {
                    let (a, b) = (over_grey(a), over_grey(b));
                    (0..3).any(|ch| (a[ch] - b[ch]).abs() >= 24)
                };
                for k in 0..2 {
                    let (line, beside): (Vec<_>, Vec<_>) = if edge.is_side() {
                        (g.x..g.right()).map(|x| (c.get(x, g.y + k), c.get(x, g.y - 1))).unzip()
                    } else {
                        (g.y..g.bottom()).map(|y| (c.get(g.x + k, y), c.get(g.x - 1, y))).unzip()
                    };
                    assert!(
                        line.iter().zip(&beside).all(|(&a, &b)| shows(a, b)),
                        "small {small} {edge:?}: grip {i}'s line {k} {line:08x?} \
                         stands out from the bar beside it {beside:08x?}"
                    );
                }
            }
        }
    }
}

#[test]
fn an_unlocked_bar_marks_each_grip_with_the_taskbar_atlas_row_27_colour() {
    let theme = theme_for(Interface::Blue);
    let s = theme.look.style().unwrap();
    let counts = TaskbarCounts { tasks: 1, quick: 2, pager: 2, ..TaskbarCounts::default() };
    let layout = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 800, false, counts, 40);
    let bar = s.part(Part::Taskbar).unwrap();
    let f = bar.frame(State::Normal);
    let want = bar.atlas.get(f.x, f.y + GRIP_ROW);
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let mut c = Canvas::new(800, 30);
    draw_taskbar(&mut c, s, &theme, &text, &start, &layout, &state_with_tasks(&["Notes"]));
    assert!(layout.grips.len() > 1);
    for g in &layout.grips {
        assert_eq!(c.get(g.x, g.y + 1), want, "the grip at {}", g.x);
    }
}

fn bar_with_strip(i: Interface, hot: bool) -> (Canvas, TaskbarLayout) {
    let theme = theme_for(i);
    let s = theme.look.style().unwrap();
    let counts = TaskbarCounts { tasks: 1, show_desktop: true, ..TaskbarCounts::default() };
    let layout = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 1920, true, counts, 40);
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let mut st = state_with_tasks(&["One"]);
    st.show_desktop_hot = hot;
    let mut c = Canvas::new(1920, layout.height as u32);
    draw_taskbar(&mut c, s, &theme, &text, &start, &layout, &st);
    (c, layout)
}

#[test]
fn the_glass_strip_replaces_the_bar_under_it() {
    let theme = theme_for(Interface::Glass);
    let s = theme.look.style().unwrap();
    let (c, layout) = bar_with_strip(Interface::Glass, false);
    let r = layout.show_desktop.unwrap();
    let mut alone = Canvas::new(1920, 40);
    s.draw(&mut alone, r, Part::ShowDesktop, State::Normal, 1);
    for (x, y) in [(0, 0), (0, 1), (7, 1), (7, 20), (14, 39)] {
        assert_eq!(
            c.get(r.x + x, y),
            alone.get(r.x + x, y),
            "({x}, {y}) is the strip's own pixel, no bar under it"
        );
    }
}

fn doubles_outside(one: &Canvas, two: &Canvas, skip: std::ops::Range<i32>) -> bool {
    (0..two.height as i32).all(|y| {
        (0..two.width as i32)
            .filter(|x| !skip.contains(&(x / 2)))
            .all(|x| two.get(x, y) == one.get(x / 2, y / 2))
    })
}

fn blue_bar_at_1_and_2(flag: bool) -> (Canvas, Canvas, std::ops::Range<i32>) {
    let theme = theme_for(Interface::Blue);
    let s = theme.look.style().unwrap();
    let counts = TaskbarCounts { tray: 1, ..TaskbarCounts::default() };
    let layout = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 800, true, counts, 40);
    let draw = |theme: &Theme, layout: &TaskbarLayout| {
        let text = TextRenderer::load(&theme.fonts);
        let start = TextRenderer::load(&s.start_text.font());
        let px = s.taskbar.start_icon * theme.scale;
        let mut ic = Canvas::new(px as u32, px as u32);
        ic.fill_rect(Rect::new(0, 0, px, px), crate::theme::Color::rgb(9, 99, 9));
        let st = TaskbarState {
            start_icon: flag.then_some(ic.into()),
            orb_glow: 100,
            ..state_with_tasks(&[])
        };
        let mut c = Canvas::new(layout.width as u32, layout.height as u32);
        draw_taskbar(&mut c, s, theme, &text, &start, layout, &st);
        c
    };
    let one = draw(&theme, &layout);
    let two = draw(&theme.scaled(2), &layout.scaled(2));
    let label = layout.start.x + 34..layout.start.right() + 2;
    (one, two, label)
}

#[test]
fn blue_s_start_mark_is_the_16_px_drawing_and_the_32_px_one_at_scale_2() {
    let (one, two, label) = blue_bar_at_1_and_2(true);
    assert!(doubles_outside(&one, &two, label), "the bar with a theme's logo doubles");
    let (one, two, label) = blue_bar_at_1_and_2(false);
    let theme = theme_for(Interface::Blue);
    let s = theme.look.style().unwrap();
    let counts = TaskbarCounts { tray: 1, ..TaskbarCounts::default() };
    let l = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 800, true, counts, 40);
    let flag = l.start.x + 10..label.end;
    assert!(doubles_outside(&one, &two, flag), "the bar around the mark doubles");
    let ink = s.start_text.color;
    let (x, y) = (l.start.x + 11, l.start.y + 6);
    crate::art::logo::assert_drawn(&one, x, y, 16, ink);
    crate::art::logo::assert_drawn(&two, 2 * x, 2 * y, 32, ink);
}

#[test]
fn the_glass_orb_carries_the_mark_in_white_without_a_theme_logo() {
    let (c, l) = glass_bar("", None);
    let s = theme_for(Interface::Glass).look.style().unwrap().taskbar.start_icon * ORB_MARK_SHARE.0
        / ORB_MARK_SHARE.1;
    let d = l.start_disc.unwrap_or(l.start);
    crate::art::logo::assert_path_drawn(
        &c,
        d.x + (d.width - s) / 2,
        d.y + (d.height - s) / 2,
        s,
        crate::theme::Color::rgb(0xff, 0xff, 0xff),
    );
}

#[test]
fn every_variant_sets_the_start_label_and_the_clock_as_blue_does() {
    use crate::blue::{Variant, style_for};
    use crate::theme::Color;
    let blue = style_for(Variant::Blue);
    for v in Variant::ALL {
        let s = style_for(v);
        let mut want = blue.start_text.clone();
        if let Some(sh) = &mut want.shadow {
            sh.color = v.scheme().inks.start_shadow;
        }
        assert_eq!(s.start_text, want, "{v:?}: the Start label");
        assert_eq!(s.taskbar, blue.taskbar, "{v:?}: the clock box and tray");
    }
    assert_eq!(
        style_for(Variant::Ember).start_text.shadow.map(|sh| sh.color),
        Some(Color::rgb(0x00, 0x00, 0x00)),
        "ember's label casts a black shadow"
    );
}

#[test]
fn blues_well_stays_put_for_any_12_hour_time() {
    let theme = theme_for(Interface::Blue);
    let shape = &theme.look.style().unwrap().taskbar;
    let counts = TaskbarCounts { tray: 2, ..TaskbarCounts::default() };
    let [a, b, c] = [39, 45, 46].map(|clock| {
        TaskbarLayout::compute(&theme.metrics, shape, 1920, true, counts, clock).notification
    });
    assert_eq!((a, b), (b, c));
}

fn blue_bar_at(pct: u32, d: i32) -> (Canvas, TaskbarLayout, Style) {
    let base = theme_for(Interface::Blue).with_text_size(pct);
    let counts = TaskbarCounts::default();
    let l = TaskbarLayout::compute(&base.metrics, &base.taskbar_shape(), 400, true, counts, 48);
    let theme = base.scaled(d);
    let s = theme.look.style().unwrap().clone();
    let text = TextRenderer::load(&theme.fonts);
    let start = TextRenderer::load(&s.start_text.font());
    let l = l.scaled(d);
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_taskbar(&mut c, &s, &theme, &text, &start, &l, &state_with_tasks(&[]));
    (c, l, s)
}

#[test]
fn blue_start_pill_grown_pins() {
    crate::pins::fonts();
    let mut got = Vec::new();
    for pct in [100, 150, 200] {
        for d in [1, 2] {
            let (c, l, _) = blue_bar_at(pct, d);
            let pill = c.copy_rect(Rect::new(0, 0, l.start.right() + 4 * d, l.height));
            got.push((format!("{pct}% s{d}"), crate::pins::fnv(&pill)));
        }
    }
    crate::pins::check("blue/start_grown", &got);
}

#[test]
fn a_bar_keeps_one_background_whatever_its_trays_width() {
    let theme = theme_for(Interface::Glass);
    let s = theme.look.style().unwrap();
    let (bar, l) = draw_glass(s, 40, &state_with_tasks(&[]));
    forget_backgrounds();
    for grown in 0..3 {
        let mut l = l.clone();
        l.notification.x -= grown * 20;
        l.notification.width += grown * 20;
        background(&bar, s, &l, false, 1);
        assert_eq!(KEPT.with_borrow(Vec::len), 1, "{grown} icons more");
    }
    let taller = Canvas::new(bar.width, bar.height + 10);
    background(&taller, s, &l, false, 1);
    assert_eq!(KEPT.with_borrow(Vec::len), 2, "another bar's stays");
}

#[test]
fn a_forgotten_background_is_painted_again() {
    let theme = theme_for(Interface::Glass);
    let s = theme.look.style().unwrap();
    let (bar, l) = draw_glass(s, 40, &state_with_tasks(&[]));
    let first = background(&bar, s, &l, false, 1);
    let kept = background(&bar, s, &l, false, 1);
    assert!(Rc::ptr_eq(&first, &kept), "kept between draws");
    crate::interfaces::forget(Interface::Classic);
    let again = background(&bar, s, &l, false, 1);
    assert!(!Rc::ptr_eq(&first, &again));
    assert_eq!(first, again);
}
