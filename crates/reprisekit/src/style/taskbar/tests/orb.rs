use super::*;

#[test]
fn the_start_label_follows_the_text_contrast() {
    let theme = theme_for(Interface::Blue);
    let style = theme.look.style().unwrap();
    let mut st = state_with_tasks(&[]);
    st.start_icon = Some(clear_start_logo());
    crate::text::contrast::assert_follows_contrast("start label", |level, ink| {
        let mut style = style.clone();
        style.start_text.color = ink;
        let start = TextRenderer::load(&style.start_text.font()).with_contrast(level);
        let r = Rect::new(0, 0, 100, 30);
        let mut c = Canvas::new(100, 30);
        c.fill_rect(r, Color::rgb(0x80, 0x80, 0x80));
        draw_start_pill(&mut c, &style, &start, r, &st, 0, 1);
        c.pixels
    });
}

#[test]
fn the_mark_stands_20_px_on_the_orb_centred_and_a_theme_logo_keeps_its_size() {
    let mut s = (*crate::glass::style(&Default::default())).clone();
    s.start_bloom = None;
    let mut st = state_with_tasks(&[]);
    let (with_mark, layout) = draw_glass(&s, 40, &st);
    st.start_icon = Some(Canvas::new(24, 24).into());
    let (without, _) = draw_glass(&s, 40, &st);
    let disc = layout.start_disc.unwrap_or(layout.start);
    let (cx, cy) = (disc.x + disc.width / 2, disc.y + disc.height / 2);
    let ink: Vec<(i32, i32)> = (0..40)
        .flat_map(|y| (disc.x..disc.right()).map(move |x| (x, y)))
        .filter(|&(x, y)| with_mark.get(x, y) != without.get(x, y))
        .collect();
    let span = |f: fn(&(i32, i32)) -> i32| {
        let v = ink.iter().map(f);
        (v.clone().min().unwrap(), v.max().unwrap())
    };
    let ((x0, x1), (y0, y1)) = (span(|p| p.0), span(|p| p.1));
    assert!(
        x0 >= cx - 10 && x1 < cx + 10,
        "across {x0}..={x1} round {cx}"
    );
    assert!(y0 >= cy - 10 && y1 < cy + 10, "down {y0}..={y1} round {cy}");
    assert!(x1 - x0 >= 15 && y1 - y0 >= 15, "{x0}..={x1}, {y0}..={y1}");
    for d in [1, 2] {
        let l = layout.scaled(d);
        let mut st = state_with_tasks(&[]);
        let i = start_icon_box(&s, &l, &st, d);
        assert_eq!((i.width, i.height), (20 * d, 20 * d), "the mark at {d}");
        let disc = l.start_disc.unwrap_or(l.start);
        assert_eq!(2 * (i.x - disc.x) + i.width, disc.width, "centred at {d}");
        st.start_icon = Some(Canvas::new(24 * d as u32, 24 * d as u32).into());
        let i = start_icon_box(&s, &l, &st, d);
        assert_eq!(i.width, 24 * d, "a theme logo at its own size at {d}");
    }
}

#[test]
fn a_lit_orb_glows_onto_the_bar_from_a_glow_built_once_per_state() {
    let s = crate::glass::build(&Default::default());
    let mut bare = s.clone();
    bare.start_bloom = None;
    let mut st = state_with_tasks(&[]);
    st.start_hot = true;
    let (lit, layout) = draw_glass(&s, 40, &st);
    let (plain, _) = draw_glass(&bare, 40, &st);
    // Left of the disc, on the bar: lighter with the glow, never darker.
    // The disc fills x 9..45 of Start, centred on row 20.
    let (x, y) = (layout.start.x + 8, layout.start.y + 20);
    let ch = |p: u32| [p >> 16, p >> 8, p].map(|c| c & 0xFF);
    let (a, b) = (ch(lit.get(x, y)), ch(plain.get(x, y)));
    assert!(a.iter().zip(&b).all(|(a, b)| a > b), "{a:?} over {b:?}");
    st.orb_glow = 0;
    assert_eq!(draw_glass(&s, 40, &st).0.pixels, plain.pixels, "orb_glow 0");
    st.orb_glow = 100;
    for (hot, pressed, look) in [
        (false, false, State::Normal),
        (true, false, State::Hot),
        (true, true, State::Pressed),
    ] {
        st.start_hot = hot;
        st.start_pressed = pressed;
        draw_glass(&s, 40, &st);
        let r = layout.start_orb(pressed).unwrap();
        let mut orb = Canvas::new(r.width as u32, r.height as u32);
        draw_start_above(&mut orb, &s, &layout, &st, 1);
        let kept = s.start_bloom.as_ref().unwrap();
        let px = start_icon_box(&s, &layout, &st, 1).width;
        kept.get(IconKey::Mark(px), 1, look, 100, || {
            panic!("{look:?} built again")
        });
    }
}

#[test]
fn a_warm_paints_the_orb_glow_drawn_at_scale_1_for_scale_2() {
    let d = crate::glass::Settings::default();
    let s = Arc::new(crate::glass::build(&d).with_rescale(move |_| crate::glass::build(&d)));
    let mut st = state_with_tasks(&[]);
    st.start_hot = true;
    draw_glass(&s, 40, &st);
    let mut logo = Canvas::new(48, 48);
    logo.fill_rect(Rect::new(8, 8, 32, 32), Color::rgb(0xFF, 0x80, 0));
    for icon in [None, Some(Arc::new(logo))] {
        st.start_icon = icon.clone();
        draw_glass(&s, 40, &st);
        let warm = (s.warm(2, icon.clone())).expect("the scale 1 glow is unpainted at scale 2");
        std::thread::spawn(move || warm.paint()).join().unwrap();
        let two = s.at_scale(2);
        let icon = icon.as_deref();
        assert!(
            keeps_orb_bloom(&two, 2, icon, State::Hot, 100),
            "the scale 2 glow round the logo ({}) is painted before the first draw",
            icon.is_some()
        );
        assert!(
            !keeps_orb_bloom(&two, 2, icon, State::Normal, 100),
            "a state not drawn at scale 1 waits for its draw"
        );
    }
}

#[test]
fn the_small_orb_centres_its_icon_on_the_disc_and_draws_its_rows_above() {
    let mut s = (*crate::glass::small_bar_style(&Default::default())).clone();
    s.start_bloom = None;
    let theme = theme_for(Interface::Glass);
    let metrics = crate::theme::Metrics {
        taskbar_height: crate::glass::SMALL_TASKBAR_HEIGHT,
        ..theme.metrics.clone()
    };
    let layout = TaskbarLayout::compute(
        &metrics,
        &s.taskbar,
        1920,
        true,
        TaskbarCounts::default(),
        60,
    );
    let magenta = crate::theme::Color::rgb(0xFF, 0, 0xFF);
    let mut icon = Canvas::new(24, 24);
    icon.fill_rect(Rect::new(0, 0, 24, 24), magenta);
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let bare = {
        let mut c = Canvas::new(1920, 30);
        s.draw(
            &mut c,
            Rect::new(0, 0, 1920, 30),
            Part::Taskbar,
            State::Normal,
            1,
        );
        c
    };
    for (hot, pressed, state) in [
        (false, false, State::Normal),
        (true, false, State::Hot),
        (false, true, State::Pressed),
    ] {
        let mut st = state_with_tasks(&[]);
        st.start_icon = Some(icon.clone().into());
        st.start_hot = hot;
        st.start_pressed = pressed;
        let mut bar = Canvas::new(1920, 30);
        draw_taskbar(&mut bar, &s, &theme, &text, &start, &layout, &st);
        assert_eq!(
            bar.get(26, 13) == bare.get(26, 13),
            pressed,
            "{state:?}: the bar draws the orb unless held"
        );
        let r = layout.start_orb(pressed).unwrap();
        let want = if pressed {
            (0, -13, 54, 43)
        } else {
            (0, -13, 54, 13)
        };
        assert_eq!((r.x, r.y, r.width, r.height), want, "{state:?}: its buffer");
        let mut orb = Canvas::new(r.width as u32, r.height as u32);
        draw_start_above(&mut orb, &s, &layout, &st, 1);
        let mut c = Canvas::new(1920, 43);
        c.blit_canvas(0, 13, &bar);
        c.blit_over(r.x, r.y + 13, &orb);
        let ink = magenta.argb();
        let at = |x, y| c.get(x, y + 13);
        assert_eq!(
            at(15, 1),
            ink,
            "{state:?}: the icon's top-left is at (15, 1)"
        );
        assert_eq!(
            at(38, 24),
            ink,
            "{state:?}: its bottom-right is at (38, 24)"
        );
        assert_ne!(
            at(15, 25),
            ink,
            "{state:?}: (15, 25), under the icon, is not its ink"
        );
        assert_ne!(
            at(15, 0),
            ink,
            "{state:?}: (15, 0), over the icon, is not its ink"
        );

        let p = s.part(Part::StartAbove).unwrap();
        let f = p.frame(state);
        for (x, y) in [(26, 8), (20, 12), (8, 11), (17, 7), (45, 12)] {
            assert_eq!(
                orb.get(x, y),
                p.atlas.get(f.x + x, f.y + y),
                "{state:?}: ({x}, {y}) is the part's pixel there"
            );
        }
    }

    let full = crate::glass::style(&Default::default());
    let l = TaskbarLayout::compute(
        &theme.metrics,
        &full.taskbar,
        1920,
        true,
        TaskbarCounts::default(),
        60,
    );
    assert_eq!(
        l.start_above,
        Some(Rect::new(0, -6, 54, 6)),
        "54x6 above the 40 px bar"
    );
    for (hot, pressed, lit) in [
        (false, false, false),
        (true, false, true),
        (false, true, true),
    ] {
        let mut st = state_with_tasks(&[]);
        st.start_hot = hot;
        st.start_pressed = pressed;
        let r = l.start_orb(pressed).unwrap();
        let mut orb = Canvas::new(r.width as u32, r.height as u32);
        draw_start_above(&mut orb, &full, &l, &st, 1);
        assert_eq!(
            orb.get(17, 4) >> 24 != 0,
            lit,
            "hot {hot}, held {pressed}: a glow at (17, -2) is {lit}"
        );
    }
}

#[test]
fn under_a_top_bar_the_small_orb_hangs_upright_with_its_glow_below() {
    let mut s = (*crate::glass::small_bar_style(&Default::default())).clone();
    s.start_bloom = None;
    let theme = theme_for(Interface::Glass);
    let metrics = crate::theme::Metrics {
        taskbar_height: crate::glass::SMALL_TASKBAR_HEIGHT,
        ..theme.metrics.clone()
    };
    let layout = TaskbarLayout::compute(
        &metrics,
        &s.taskbar,
        1920,
        true,
        TaskbarCounts::default(),
        60,
    )
    .on_edge(Edge::Top);
    let magenta = crate::theme::Color::rgb(0xFF, 0, 0xFF);
    let icon = solid_icon(magenta, 24);
    let text = TextRenderer::load(&FontConfig::default());
    let start = TextRenderer::load(&s.start_text.font());
    let button = s.part(Part::StartButton).unwrap();
    let above = s.part(Part::StartAbove).unwrap();
    for (hot, pressed, state) in [
        (false, false, State::Normal),
        (true, false, State::Hot),
        (false, true, State::Pressed),
    ] {
        let mut st = state_with_tasks(&[]);
        st.start_icon = Some(icon.clone().into());
        st.start_hot = hot;
        st.start_pressed = pressed;
        let mut bar = Canvas::new(1920, 30);
        draw_taskbar(&mut bar, &s, &theme, &text, &start, &layout, &st);
        let r = layout.start_orb(pressed).unwrap();
        let mut orb = Canvas::new(r.width as u32, r.height as u32);
        draw_start_above(&mut orb, &s, &layout, &st, 1);
        let mut c = Canvas::new(1920, 43);
        c.blit_over(0, 0, &bar);
        c.blit_over(r.x, r.y, &orb);

        let mut want = Canvas::new(1920, 43);
        let full = Rect::new(0, 0, 1920, 30);
        want.with_rows_flipped(full, |w| s.draw(w, full, Part::Taskbar, State::Normal, 1));
        // The edge lines under the disc are the edge test's; this one checks where the orb goes.
        clear_edge_under_disc(&mut want, &layout, 1);
        s.draw(
            &mut want,
            Rect::new(0, -8, 54, 13),
            Part::StartAbove,
            state,
            1,
        );
        s.draw(
            &mut want,
            Rect::new(0, 5, 54, 30),
            Part::StartButton,
            state,
            1,
        );
        want.blit_canvas(15, 6, &icon);
        let (bf, af) = (button.frame(state), above.frame(state));
        for x in 0..54 {
            for y in 0..35 {
                assert_eq!(
                    c.get(x, y),
                    want.get(x, y),
                    "{state:?}: ({x}, {y}) is the orb drawn upright 5 rows lower"
                );
            }
            for y in 30..35 {
                assert_eq!(
                    orb.get(x, y - r.y),
                    button.atlas.get(bf.x + x, bf.y + y - 5),
                    "{state:?}: ({x}, {y}) is the button's row {}",
                    y - 5
                );
            }
            for y in 35..43 {
                assert_eq!(
                    orb.get(x, y - r.y),
                    above.atlas.get(af.x + x, af.y + 42 - y),
                    "{state:?}: ({x}, {y}) is the row {} above turned over",
                    42 - y
                );
            }
        }
        let ink = magenta.argb();
        assert_eq!(
            c.get(15, 6),
            ink,
            "{state:?}: the icon's top-left at (15, 6)"
        );
        assert_eq!(
            c.get(38, 29),
            ink,
            "{state:?}: its bottom-right at (38, 29)"
        );
        assert_ne!(c.get(15, 5), ink, "{state:?}: (15, 5) is over the icon");
        assert_ne!(c.get(15, 30), ink, "{state:?}: (15, 30) is under the icon");
    }

    let mut full = (*crate::glass::style(&Default::default())).clone();
    full.start_bloom = None;
    let l = TaskbarLayout::compute(
        &theme.metrics,
        &full.taskbar,
        1920,
        true,
        TaskbarCounts::default(),
        60,
    )
    .on_edge(Edge::Top);
    let above = full.part(Part::StartAbove).unwrap();
    for (hot, pressed, state) in [
        (false, false, State::Normal),
        (true, false, State::Hot),
        (false, true, State::Pressed),
    ] {
        let mut st = state_with_tasks(&[]);
        st.start_hot = hot;
        st.start_pressed = pressed;
        let r = l.start_orb(pressed).unwrap();
        let mut orb = Canvas::new(r.width as u32, r.height as u32);
        draw_start_above(&mut orb, &full, &l, &st, 1);
        let f = above.frame(state);
        for x in 0..54 {
            for y in 40..46 {
                assert_eq!(
                    orb.get(x, y - r.y),
                    above.atlas.get(f.x + x, f.y + 45 - y),
                    "{state:?}: ({x}, {y}) is the row {} above turned over",
                    45 - y
                );
            }
        }
    }
}

#[test]
fn a_bar_grown_with_the_text_draws_the_orb_round_and_centred() {
    let mut s = (*crate::glass::style(&Default::default())).clone();
    s.start_bloom = None;
    let bare = s.clone().without_part(Part::StartButton);
    let mut st = state_with_tasks(&[]);
    st.start_icon = Some(Canvas::new(24, 24).into());
    for h in [40, 68] {
        let (orb, layout) = draw_glass(&s, h, &st);
        let (under, _) = draw_glass(&bare, h, &st);
        let ink: Vec<(i32, i32)> = (0..h)
            .flat_map(|y| (layout.start.x..layout.start.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| orb.get(x, y) != under.get(x, y))
            .collect();
        let span = |f: fn(&(i32, i32)) -> i32| {
            let v = ink.iter().map(f);
            (v.clone().min().unwrap(), v.max().unwrap())
        };
        let ((x0, x1), (y0, y1)) = (span(|p| p.0), span(|p| p.1));
        assert_eq!((x1 - x0 + 1, y1 - y0 + 1), (36, 36), "{h} px: a 36 px disc");
        assert_eq!(y0 + y1 + 1, h, "{h} px: centred down the bar");
    }
}

/// The bar drawn by `s` with the orb's own buffer laid over it, cut to the orb's columns; the bar's
/// top row is at the returned y.
fn orb_on_bar(s: &Style, layout: &TaskbarLayout, st: &TaskbarState, sc: i32) -> (Canvas, i32) {
    let theme = theme_for(Interface::Glass).scaled(sc);
    let text = TextRenderer::load(&theme.fonts);
    let start = TextRenderer::load(&s.start_text.font());
    let mut bar = Canvas::new(layout.width as u32, layout.height as u32);
    draw_taskbar(&mut bar, s, &theme, &text, &start, layout, st);
    let r = layout.start_orb(st.start_pressed).unwrap();
    let mut orb = Canvas::new(r.width as u32, r.height as u32);
    draw_start_above(&mut orb, s, layout, st, sc);
    let top = (-r.y).max(0);
    let mut c = Canvas::new(
        r.right() as u32,
        (top + layout.height.max(r.bottom())) as u32,
    );
    c.blit_over(
        0,
        top,
        &bar.copy_rect(Rect::new(0, 0, r.right(), layout.height)),
    );
    c.blit_over(r.x, r.y + top, &orb);
    (c, top)
}

/// `s` with its bar's edge rows drawn as the glass row inside them.
fn without_edge_lines(s: &Style, sc: i32) -> Style {
    let mut bar = s.part(Part::Taskbar).unwrap().clone();
    let f = bar.frame(State::Normal);
    let rows = GLASS_BAR_EDGE_ROWS * sc;
    for x in f.x..f.right() {
        let glass = bar.atlas.get(x, f.y + rows);
        for y in f.y..f.y + rows {
            bar.atlas.put_raw(x, y, glass);
        }
    }
    s.clone().with_part(Part::Taskbar, bar)
}

fn small_glass_layout(s: &Style, edge: Edge, sc: i32) -> TaskbarLayout {
    let metrics = crate::theme::Metrics {
        taskbar_height: crate::glass::SMALL_TASKBAR_HEIGHT,
        ..theme_for(Interface::Glass).metrics.clone()
    };
    TaskbarLayout::compute(
        &metrics,
        &s.taskbar,
        1920,
        true,
        TaskbarCounts::default(),
        60,
    )
    .on_edge(edge)
    .scaled(sc)
}

/// The bar's edge rows on `edge`, device px from the bar's top.
fn edge_rows(layout: &TaskbarLayout, sc: i32) -> std::ops::Range<i32> {
    let (rows, h) = (GLASS_BAR_EDGE_ROWS * sc, layout.height);
    match layout.edge {
        Edge::Bottom => 0..rows,
        _ => h - rows..h,
    }
}

/// The disc's cover of device pixel (x, y): 1 whole, 0 untouched.
fn disc_cover(layout: &TaskbarLayout, x: i32, y: i32) -> f64 {
    let d = layout.start_disc.unwrap();
    let r = f64::from(d.width) / 2.0;
    let (cx, cy) = (f64::from(d.x) + r, f64::from(d.y) + r);
    crate::shape::ellipse(f64::from(x), f64::from(y), cx, cy, r, r)
}

const ORB_STATES: [(bool, bool, State); 3] = [
    (false, false, State::Normal),
    (true, false, State::Hot),
    (false, true, State::Pressed),
];

#[test]
fn the_glass_orb_covers_the_bars_edge_lines_where_its_disc_stands_past_the_bar() {
    let style = crate::glass::small_bar_style(&Default::default());
    for sc in [1, 2] {
        let s = style.at_scale(sc);
        let plain = without_edge_lines(&s, sc);
        for edge in [Edge::Bottom, Edge::Top] {
            let layout = small_glass_layout(&s, edge, sc);
            let d = layout.start_disc.unwrap();
            for (hot, pressed, state) in ORB_STATES {
                let mut st = state_with_tasks(&[]);
                st.start_hot = hot;
                st.start_pressed = pressed;
                let (c, top) = orb_on_bar(&s, &layout, &st, sc);
                let (want, _) = orb_on_bar(&plain, &layout, &st, sc);
                let at = format!("{edge:?} s{sc} {state:?}");
                let mut under = 0;
                for y in edge_rows(&layout, sc) {
                    for x in 0..c.width as i32 {
                        let (got, bare) = (c.get(x, y + top), want.get(x, y + top));
                        let k = disc_cover(&layout, x, y);
                        if k >= 1.0 {
                            under += 1;
                            assert_eq!(
                                got, bare,
                                "{at}: ({x}, {y}) under the disc is the orb over a bar with no edge lines"
                            );
                        } else if k <= 0.0 {
                            assert_ne!(
                                got, bare,
                                "{at}: ({x}, {y}) off the disc keeps the edge line"
                            );
                        }
                    }
                }
                assert!(under >= 20 * sc, "{at}: {under} edge pixels under the disc");
                assert!(
                    (d.x..d.right())
                        .any(|x| disc_cover(&layout, x, edge_rows(&layout, sc).start) == 0.0),
                    "{at}: the disc's box reaches past the disc on the edge rows"
                );
            }
        }
    }
}

#[test]
fn the_cut_edge_blends_between_line_and_glass_on_the_discs_rim_at_scale_2() {
    let s = crate::glass::small_bar_style(&Default::default()).at_scale(2);
    let layout = small_glass_layout(&s, Edge::Bottom, 2);
    let full = Rect::new(0, 0, layout.width, layout.height);
    let mut lined = Canvas::new(layout.width as u32, layout.height as u32);
    s.draw(&mut lined, full, Part::Taskbar, State::Normal, 2);
    let mut cut = lined.clone();
    clear_edge_under_disc(&mut cut, &layout, 2);
    let rows = edge_rows(&layout, 2);
    let inside = rows.end;
    let d = layout.start_disc.unwrap();
    let between = |a: u32, b: u32, c: u32| (a < c && c < b) || (b < c && c < a);
    let blended = rows.clone().any(|y| {
        (d.x..d.right()).any(|x| {
            let k = disc_cover(&layout, x, y);
            let (line, glass, got) = (lined.get(x, y), lined.get(x, inside), cut.get(x, y));
            k > 0.0
                && k < 1.0
                && [0, 8, 16, 24]
                    .iter()
                    .any(|&sh| between(line >> sh & 0xFF, glass >> sh & 0xFF, got >> sh & 0xFF))
        })
    });
    assert!(
        blended,
        "a rim pixel on the edge rows lies between the line and the glass"
    );
}

#[test]
fn the_orb_over_the_bars_edge_pins_for_glass_and_onyx_at_scale_1_and_2() {
    let onyx = crate::glass::Settings {
        style: crate::glass::Style::Onyx,
        ..Default::default()
    };
    let looks = [
        (
            "glass small",
            crate::glass::small_bar_style(&Default::default()),
        ),
        ("onyx small", crate::glass::small_bar_style(&onyx)),
    ];
    let mut got = Vec::new();
    for (name, style) in looks {
        for sc in [1, 2] {
            let s = style.at_scale(sc);
            for edge in [Edge::Bottom, Edge::Top] {
                let layout = small_glass_layout(&s, edge, sc);
                for (hot, pressed, state) in ORB_STATES {
                    let mut st = state_with_tasks(&[]);
                    st.start_hot = hot;
                    st.start_pressed = pressed;
                    let (c, _) = orb_on_bar(&s, &layout, &st, sc);
                    got.push((
                        format!("{name} {edge:?} s{sc} {state:?}"),
                        crate::pins::fnv(&c),
                    ));
                }
            }
        }
    }
    crate::pins::check("glass/orb_on_bar_edge", &got);
}

#[test]
fn under_high_contrast_white_the_start_mark_is_inked_in_the_button_text() {
    use crate::glass::{Settings, Style as Look, contrast::Contrast};
    let ink = Contrast::White.colors().button_text.argb();
    for look in [Look::Glass, Look::Onyx] {
        let s = crate::glass::style(&Settings {
            style: look,
            contrast: Some(Contrast::White),
            ..Settings::default()
        });
        let metrics = theme_for(Interface::Glass).metrics;
        let counts = TaskbarCounts::default();
        let layout = TaskbarLayout::compute(&metrics, &s.taskbar, 1920, true, counts, 60);
        let mut st = state_with_tasks(&[]);
        let (marked, _) = orb_on_bar(&s, &layout, &st, 1);
        st.start_icon = Some(clear_start_logo());
        let (bare, _) = orb_on_bar(&s, &layout, &st, 1);
        let n = (0..marked.height as i32)
            .flat_map(|y| (0..marked.width as i32).map(move |x| (x, y)))
            .filter(|&(x, y)| marked.get(x, y) == ink && bare.get(x, y) != ink)
            .count();
        assert!(n >= 40, "{look:?}: the mark is in the button text, {n} px");
    }
}
