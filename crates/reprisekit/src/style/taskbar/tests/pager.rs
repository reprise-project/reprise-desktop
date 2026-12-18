use super::*;

fn peak_lum(c: &Canvas, xs: std::ops::Range<i32>, ys: std::ops::Range<i32>) -> i32 {
    ys.flat_map(|y| xs.clone().map(move |x| (x, y)))
        .map(|(x, y)| lum(c.get(x, y)))
        .max()
        .unwrap_or(0)
}

#[test]
fn a_glass_pager_lights_the_current_desktop_with_a_line_over_its_foot() {
    use crate::taskbar::PagerMark;
    for small in [false, true] {
        let (c, cells, bar) = glass_pager(PagerMark::Light, None, small);
        let (r0, r1) = (cells[0], cells[1]);
        assert_eq!(r1.width, 23, "a pager cell is 23 px");
        let (line, foot) = (r1.bottom() - 2, r1.bottom() - 1);
        assert!(
            lum(c.get(r1.x + 11, line)) > lum(c.get(r0.x + 11, line)) + 20,
            "small {small}: the row over the current cell's foot is lit"
        );
        for x in r1.x..r1.right() {
            assert_eq!(
                c.get(x, foot),
                bar.get(x, foot),
                "small {small}: the foot row stays bar at column {x}"
            );
        }
        let peak = (r1.x..r1.right())
            .max_by_key(|&x| lum(c.get(x, line)))
            .unwrap();
        assert_eq!(
            peak,
            r1.x + 11,
            "small {small}: the light peaks at the cell's middle column"
        );
        for x in [r1.x, r1.right() - 1] {
            for y in r1.y..r1.bottom() {
                assert_eq!(
                    c.get(x, y),
                    bar.get(x, y),
                    "small {small}: the light ends inside the cell, its outer column {x} is bar at row {y}"
                );
            }
        }
        for (x, y) in (0..3).flat_map(|x| (0..3).map(move |y| (x, y))) {
            assert_eq!(
                c.get(r1.x + x, r1.y + y),
                bar.get(r1.x + x, r1.y + y),
                "small {small}: no frame at the current cell's top left ({x}, {y})"
            );
        }
        let rows = r1.y..r1.bottom() - 7;
        assert!(
            peak_lum(&c, r0.x..r0.right(), rows.clone()) < peak_lum(&c, r1.x..r1.right(), rows),
            "small {small}: another desktop's number is dimmer than the current one's"
        );
    }
}

#[test]
fn glass_pager_pins() {
    use crate::taskbar::PagerMark;
    crate::pins::fonts();
    let mut got = Vec::new();
    for small in [false, true] {
        for pct in [100, 200] {
            for sc in [1, 2] {
                let mut theme = theme_for(Interface::Glass);
                if small {
                    crate::interfaces::small_bar(&mut theme, &Default::default());
                }
                let theme = theme.with_text_size(pct);
                let s = theme.look.style().unwrap();
                let counts = TaskbarCounts {
                    pager: 4,
                    ..TaskbarCounts::default()
                };
                let mut layout =
                    TaskbarLayout::compute(&theme.metrics, &s.taskbar, 400, true, counts, 60);
                layout.lay_tasks(
                    &theme.metrics,
                    &s.taskbar,
                    &[],
                    crate::taskbar::TaskRow::Icons,
                );
                let (theme, layout) = (theme.scaled(sc), layout.scaled(sc));
                let text = TextRenderer::load(&theme.fonts);
                let start = TextRenderer::load(&s.start_text.font());
                let mut st = state_with_tasks(&[]);
                st.pager = vec![crate::taskbar::PagerButton::default(); 4];
                st.pager[1].current = true;
                st.pager_hot = Some(2);
                st.pager_mark = PagerMark::Light;
                let mut c = Canvas::new(layout.width as u32, layout.height as u32);
                draw_taskbar(&mut c, s, &theme, &text, &start, &layout, &st);
                let (first, last) = (layout.pager[0], layout.pager[3]);
                let cells = Rect::new(first.x, 0, last.right() - first.x, layout.height);
                let bar = if small { 30 } else { 40 };
                got.push((
                    format!("{bar} px bar {pct}% s{sc}"),
                    crate::pins::fnv(&c.copy_rect(cells)),
                ));
            }
        }
    }
    crate::pins::check("glass/pager", &got);
}

#[test]
fn a_glass_pager_drop_target_takes_the_hot_tile_under_the_light_mark() {
    use crate::taskbar::PagerMark;
    for small in [false, true] {
        let mut theme = theme_for(Interface::Glass);
        if small {
            theme.metrics.taskbar_height = crate::glass::SMALL_TASKBAR_HEIGHT;
            theme.look =
                crate::paint::Look::Styled(crate::glass::small_bar_style(&Default::default()));
        }
        let (drop, cells, _) =
            pager_bar_with(&theme, PagerMark::Light, &[], |st| st.pager_drop = Some(2));
        let (tile, _, _) = pager_bar(&theme, PagerMark::Tile, Some(2));
        let (hover, _, _) = pager_bar(&theme, PagerMark::Light, Some(2));
        let (rest, _, _) = pager_bar(&theme, PagerMark::Light, None);
        let r = cells[2];
        assert_eq!(
            drop.copy_rect(r).pixels,
            tile.copy_rect(r).pixels,
            "small {small}: the drop target is the Tile mark's hot cell"
        );
        assert_ne!(
            drop.copy_rect(r).pixels,
            hover.copy_rect(r).pixels,
            "small {small}: the drop target is not the hover look"
        );
        for i in [0, 1, 3] {
            assert_eq!(
                drop.copy_rect(cells[i]).pixels,
                rest.copy_rect(cells[i]).pixels,
                "small {small}: cell {i} stays at rest"
            );
        }
    }
}

#[test]
fn glass_pager_drop_pins() {
    use crate::taskbar::PagerMark;
    crate::pins::fonts();
    let mut got = Vec::new();
    for small in [false, true] {
        for sc in [1, 2] {
            let mut theme = theme_for(Interface::Glass);
            if small {
                crate::interfaces::small_bar(&mut theme, &Default::default());
            }
            let s = theme.look.style().unwrap();
            let counts = TaskbarCounts {
                pager: 4,
                ..TaskbarCounts::default()
            };
            let mut layout =
                TaskbarLayout::compute(&theme.metrics, &s.taskbar, 400, true, counts, 60);
            layout.lay_tasks(
                &theme.metrics,
                &s.taskbar,
                &[],
                crate::taskbar::TaskRow::Icons,
            );
            let (theme, layout) = (theme.scaled(sc), layout.scaled(sc));
            let text = TextRenderer::load(&theme.fonts);
            let start = TextRenderer::load(&s.start_text.font());
            let mut st = state_with_tasks(&[]);
            st.pager = vec![crate::taskbar::PagerButton::default(); 4];
            st.pager[1].current = true;
            st.pager_drop = Some(2);
            st.pager_mark = PagerMark::Light;
            let mut c = Canvas::new(layout.width as u32, layout.height as u32);
            draw_taskbar(&mut c, s, &theme, &text, &start, &layout, &st);
            let bar = if small { 30 } else { 40 };
            got.push((
                format!("{bar} px bar s{sc}"),
                crate::pins::fnv(&c.copy_rect(layout.pager[2])),
            ));
        }
    }
    crate::pins::check("glass/pager-drop", &got);
}

#[test]
fn a_glass_pager_tile_is_short_and_centred() {
    use crate::taskbar::PagerMark;
    for (small, top, h) in [(false, 8, 24), (true, 5, 20)] {
        for hot in [None, Some(1), Some(2)] {
            let (c, cells, bar) = glass_pager(PagerMark::Tile, hot, small);
            let mut lit = vec![cells[1]];
            lit.extend(hot.map(|i| cells[i]));
            for r in lit {
                for y in (0..top).chain(top + h..r.height) {
                    for x in r.x..r.right() {
                        assert_eq!(
                            c.get(x, r.y + y),
                            bar.get(x, r.y + y),
                            "small {small} hot {hot:?}: no tile at ({x}, {y}) outside rows {top}..{}",
                            top + h
                        );
                    }
                }
                let mid = r.y + top + h / 2;
                assert_ne!(
                    c.get(r.x + 1, mid),
                    bar.get(r.x + 1, mid),
                    "small {small} hot {hot:?}: the tile starts 1 px in"
                );
                assert_ne!(
                    c.get(r.x + 21, mid),
                    bar.get(r.x + 21, mid),
                    "small {small} hot {hot:?}: the tile ends 1 px before the cell does"
                );
                for x in [r.x, r.x + 22] {
                    assert_eq!(
                        c.get(x, mid),
                        bar.get(x, mid),
                        "small {small} hot {hot:?}: the tile is 21 px wide, column {x} is bar"
                    );
                }
            }
            let mid = cells[0].y + top + h / 2;
            assert_eq!(
                c.get(cells[0].x + 1, mid),
                bar.get(cells[0].x + 1, mid),
                "small {small} hot {hot:?}: another desktop at rest has no tile"
            );
        }
    }
}

#[test]
fn a_hot_glass_pager_cell_lights_its_edges() {
    use crate::taskbar::PagerMark;
    let (c, cells, bar) = glass_pager(PagerMark::Light, Some(2), false);
    let r = cells[2];
    let mid = r.y + r.height / 2;
    for x in [r.x, r.x + 1, r.right() - 2, r.right() - 1] {
        assert_ne!(c.get(x, mid), bar.get(x, mid), "edge column {x} is lit");
    }
    let foot = r.bottom() - 1;
    assert_eq!(
        c.get(r.x + 11, foot),
        bar.get(r.x + 11, foot),
        "no foot light"
    );
    let (hot, cells, _) = glass_pager(PagerMark::Light, Some(1), false);
    let (rest, _, _) = glass_pager(PagerMark::Light, None, false);
    let r = cells[1];
    for x in [r.x, r.right() - 1] {
        assert_ne!(
            hot.get(x, mid),
            bar.get(x, mid),
            "current: edge column {x} is lit"
        );
    }
    assert_eq!(
        hot.get(r.x + 11, foot),
        rest.get(r.x + 11, foot),
        "current: the foot light stays"
    );
}

#[test]
fn blue_ignores_the_pager_mark() {
    use crate::taskbar::PagerMark;
    let theme = theme_for(Interface::Blue);
    let s = theme.look.style().unwrap();
    let (light, cells, bar) = pager_bar(&theme, PagerMark::Light, None);
    let (tile, _, _) = pager_bar(&theme, PagerMark::Tile, None);
    assert_eq!(light.pixels, tile.pixels, "both marks draw alike");
    let r = cells[1];
    let mut want = bar.clone();
    s.draw(&mut want, r, Part::TaskButton, State::Checked, 1);
    for (x, y) in [
        (r.x + 1, r.y + 2),
        (r.x, r.y),
        (r.right() - 1, r.bottom() - 1),
    ] {
        assert_eq!(
            light.get(x, y),
            want.get(x, y),
            "the current cell is a Checked button at ({x}, {y})"
        );
    }
}

fn glass_theme(mode: crate::glass::Mode, small: bool) -> Theme {
    let g = crate::glass::Settings {
        mode,
        ..Default::default()
    };
    let mut theme = crate::interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
    if small {
        crate::interfaces::small_bar(&mut theme, &g);
    }
    theme
}

#[test]
fn an_asking_glass_pager_cell_glows_amber_under_either_mark() {
    use crate::taskbar::PagerMark;
    for mark in PagerMark::ALL {
        for small in [false, true] {
            let theme = glass_theme(crate::glass::Mode::Light, small);
            let (rest, cells, _) = pager_bar_asking(&theme, mark, None, &[]);
            let (asked, _, _) = pager_bar_asking(&theme, mark, None, &[0, 1]);
            let text = TextRenderer::load(&theme.fonts);
            let tile =
                super::super::buttons::pager_tile_rect(&text, cells[0], theme.fonts.size_px, 1);
            let (x, y) = (tile.x + 10, tile.bottom() - 3);
            let [r, _, b] = over_grey(asked.get(x, y));
            assert!(
                r > b + 30,
                "{mark:?} small {small}: the asking cell's foot is amber, got {:08x}",
                asked.get(x, y)
            );
            assert_ne!(asked.get(x, y), rest.get(x, y), "{mark:?} small {small}");
            assert_eq!(
                pixels(&asked, cells[1]),
                pixels(&rest, cells[1]),
                "{mark:?} small {small}: the current desktop ignores attention"
            );
            let (hot, _, _) = pager_bar_asking(&theme, mark, Some(0), &[0]);
            let (lone, _, _) = pager_bar_asking(&theme, mark, None, &[0]);
            assert_eq!(
                pixels(&hot, cells[0]),
                pixels(&lone, cells[0]),
                "{mark:?} small {small}: under the pointer the asking cell draws as at rest"
            );
        }
    }
}

#[test]
fn an_asking_blue_pager_cell_is_an_attention_button() {
    use crate::taskbar::PagerMark;
    let theme = theme_for(Interface::Blue);
    let s = theme.look.style().unwrap();
    let (c, cells, bar) = pager_bar_asking(&theme, PagerMark::Light, None, &[0]);
    let r = cells[0];
    let mut want = bar.clone();
    s.draw(&mut want, r, Part::TaskButton, State::Attention, 1);
    for (x, y) in [(r.x + 1, r.y + 2), (r.right() - 1, r.bottom() - 1)] {
        assert_eq!(c.get(x, y), want.get(x, y), "({x}, {y})");
    }
}

#[test]
fn glass_pager_attention_pins() {
    use crate::taskbar::PagerMark;
    crate::pins::fonts();
    let mut got = Vec::new();
    for mode in [crate::glass::Mode::Light, crate::glass::Mode::Dark] {
        for mark in PagerMark::ALL {
            for sc in [1, 2] {
                let theme = glass_theme(mode, false);
                let s = theme.look.style().unwrap();
                let counts = TaskbarCounts {
                    pager: 4,
                    ..TaskbarCounts::default()
                };
                let mut layout =
                    TaskbarLayout::compute(&theme.metrics, &s.taskbar, 400, true, counts, 60);
                layout.lay_tasks(
                    &theme.metrics,
                    &s.taskbar,
                    &[],
                    crate::taskbar::TaskRow::Icons,
                );
                let (theme, layout) = (theme.scaled(sc), layout.scaled(sc));
                let text = TextRenderer::load(&theme.fonts);
                let start = TextRenderer::load(&s.start_text.font());
                let mut st = state_with_tasks(&[]);
                st.pager = vec![crate::taskbar::PagerButton::default(); 4];
                st.pager[1].current = true;
                st.pager[2].attention = true;
                st.pager[2].occupied = true;
                st.pager_hot = Some(2);
                st.pager_mark = mark;
                let mut c = Canvas::new(layout.width as u32, layout.height as u32);
                draw_taskbar(&mut c, s, &theme, &text, &start, &layout, &st);
                let (first, last) = (layout.pager[0], layout.pager[3]);
                let cells = Rect::new(first.x, 0, last.right() - first.x, layout.height);
                got.push((
                    format!("{mode:?} {} s{sc}", mark.name()),
                    crate::pins::fnv(&c.copy_rect(cells)),
                ));
            }
        }
    }
    crate::pins::check("glass/pager_attention", &got);
}

#[test]
fn a_dimmed_number_follows_the_text_contrast() {
    let text = crate::text::TextRenderer::load(&theme_for(Interface::Glass).fonts);
    crate::text::contrast::assert_follows_contrast("dimmed pager number", |level, ink| {
        let r = Rect::new(0, 0, 40, 24);
        let mut c = Canvas::new(40, 24);
        c.fill_rect(r, Color::rgb(0xC0, 0xC0, 0xC0));
        let text = text.with_contrast(level);
        let dim = super::super::buttons::PAGER_DIM;
        super::super::buttons::draw_dimmed_number(&mut c, &text, r, "2", ink, dim, 11);
        c.pixels
    });
}

/// A dimmed label's colour glyphs dim with its ink: each pixel is the full-strength drawing laid
/// over the bar at the label's alpha, at each text contrast.
#[test]
fn a_dimmed_label_dims_its_colour_glyphs_too() {
    use crate::text::Contrast;
    crate::pins::fonts();
    let bar = Color::rgb(0x20, 0x40, 0x80);
    let fonts = theme_for(Interface::Glass).fonts;
    for (level, ink, s) in [Contrast::Off, Contrast::Strong]
        .into_iter()
        .flat_map(|l| [(l, Color::rgb(0xFF, 0xFF, 0xFF)), (l, Color::rgb(0, 0, 0))])
        .flat_map(|(l, ink)| [(l, ink, 1), (l, ink, 2)])
    {
        let text = crate::text::TextRenderer::load(&fonts).with_contrast(level);
        let r = Rect::new(0, 0, 40, 24);
        let blank = || {
            let mut c = Canvas::with_scale(40, 24, s);
            c.fill_rect(r, bar);
            c
        };
        let mut full = blank();
        text.for_output(s).draw(
            &mut full,
            r,
            "2😀",
            crate::taskbar::PAGER_BOLD,
            ink,
            Align::Center,
            11,
        );
        let mut dimmed = blank();
        super::super::buttons::draw_dimmed_number(
            &mut dimmed,
            text.for_output(s),
            r,
            "2😀",
            ink,
            super::super::buttons::PAGER_DIM,
            11,
        );
        let a = super::super::buttons::PAGER_DIM;
        let mix = |b: u32, f: u32, sh: u32| {
            let (b, f) = ((b >> sh) & 0xFF, (f >> sh) & 0xFF);
            (f * a + b * (255 - a)) / 255
        };
        let off: Vec<_> = (full.pixels.iter().zip(&dimmed.pixels).enumerate())
            .filter(|&(_, (&f, &d))| {
                [16, 8, 0]
                    .iter()
                    .any(|&sh| mix(bar.argb(), f, sh).abs_diff((d >> sh) & 0xFF) > 3)
            })
            .map(|(i, (&f, &d))| (i, format!("{f:08x}"), format!("{d:08x}")))
            .take(4)
            .collect();
        assert_eq!(
            off,
            Vec::new(),
            "{level:?} {ink:?} at scale {s}: (pixel, full, dimmed) off the 70% mix"
        );
    }
}

#[test]
fn a_hovered_pager_cell_shows_the_highlight_in_each_scheme_under_either_mark() {
    use crate::glass::{Settings, Style as Look, contrast::Contrast};
    use crate::taskbar::PagerMark;
    for look in [Look::Glass, Look::Onyx] {
        for c in Contrast::ALL {
            let ink = c.colors().hilight.argb();
            let settings = Settings {
                style: look,
                contrast: Some(c),
                ..Settings::default()
            };
            let theme = crate::interfaces::theme_with(
                Interface::Glass,
                Default::default(),
                false,
                &settings,
            );
            let s = theme.look.style().unwrap();
            for (mark, sc) in PagerMark::ALL.into_iter().flat_map(|m| [(m, 1), (m, 2)]) {
                let counts = TaskbarCounts {
                    pager: 4,
                    ..TaskbarCounts::default()
                };
                let mut layout =
                    TaskbarLayout::compute(&theme.metrics, &s.taskbar, 400, true, counts, 60);
                layout.lay_tasks(
                    &theme.metrics,
                    &s.taskbar,
                    &[],
                    crate::taskbar::TaskRow::Icons,
                );
                let (theme, layout) = (theme.scaled(sc), layout.scaled(sc));
                let text = TextRenderer::load(&theme.fonts);
                let start = TextRenderer::load(&s.start_text.font());
                let draw = |hot| {
                    let mut st = state_with_tasks(&[]);
                    st.pager = vec![crate::taskbar::PagerButton::default(); 4];
                    st.pager[1].current = true;
                    st.pager_hot = hot;
                    st.pager_mark = mark;
                    let mut c = Canvas::new(layout.width as u32, layout.height as u32);
                    draw_taskbar(&mut c, s, &theme, &text, &start, &layout, &st);
                    c
                };
                let cell = layout.pager[2];
                let n = newly_inked(&draw(Some(2)), &draw(None), cell, ink);
                assert!(
                    n >= 2 * pager_tile_rect(&text, cell, theme.fonts.size_px, sc).height,
                    "{look:?} {} {} @{sc}: the hovered cell inks a ring in the highlight, {n} px",
                    c.name(),
                    mark.name()
                );
            }
        }
    }
}
