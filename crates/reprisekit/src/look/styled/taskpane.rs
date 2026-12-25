use crate::look::Paint;
use crate::look::styled::state;
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State, Style};
use crate::text::{Align, TextRenderer};

pub fn draw_back(st: &Style, c: &mut Canvas, r: Rect, s: i32) -> bool {
    if st.part(Part::TaskPane).is_none() {
        return false;
    }
    st.draw(c, r, Part::TaskPane, State::Normal, s);
    true
}

#[expect(clippy::too_many_arguments)]
pub fn draw_header(
    st: &Style,
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    title_r: Rect,
    title: &str,
    open: bool,
    ptr: Interaction,
    px: u32,
) -> bool {
    let (button, mark) = if open {
        (Part::TaskCollapse, Part::TaskCollapseMark)
    } else {
        (Part::TaskExpand, Part::TaskExpandMark)
    };
    let (Some(_), Some(img)) = (st.part(Part::TaskGroupHeader), st.part(button)) else {
        return false;
    };
    let s = p.s;
    let state = state(true, ptr);
    st.draw(c, r, Part::TaskGroupHeader, State::Normal, s);
    // An atlas holds `scale` px per design px.
    let frame = img.frame(state);
    let (w, h) = (frame.width / img.scale * s, frame.height / img.scale * s);
    if r.height == h {
        st.draw(c, Rect::new(r.right() - w, r.y, w, h), button, state, s);
    } else if let Some(img) = st.part(mark) {
        // A band grown with the text centres the mark, drawn without the 100% rows behind it.
        let frame = img.frame(state);
        let (w, h) = (frame.width / img.scale * s, frame.height / img.scale * s);
        let y = r.y + (r.height - h) / 2;
        st.draw(c, Rect::new(r.right() - w, y, w, h), mark, state, s);
    }
    let lit = if state == State::Normal { State::Normal } else { State::Hot };
    let ink = st.text_color(Part::TaskGroupHeader, lit).unwrap_or(p.cs.button_text);
    text.draw(c, title_r, title, true, ink, Align::Left, px);
    true
}

pub fn draw_body(st: &Style, c: &mut Canvas, r: Rect, s: i32) -> bool {
    if st.part(Part::TaskGroupBody).is_none() {
        return false;
    }
    st.draw(c, r, Part::TaskGroupBody, State::Normal, s);
    true
}

#[cfg(test)]
mod tests {
    use crate::blue::Variant;
    use crate::controls::taskpane::{self, Row, Section, TaskPane};
    use crate::interface::Interface;
    use crate::interfaces::{blue_theme, theme_for};
    use crate::look::widgets::Interaction;
    use crate::look::widgets::taskpane::{draw_header, link_ink};
    use crate::raster::{Canvas, Rect};
    use crate::style::{Part, State};
    use crate::text::TextRenderer;
    use crate::theme::Color;
    use crate::theme::FontConfig;

    const BAND_W: i32 = 185;

    const SENTINEL: Color = Color::rgb(1, 2, 3);

    fn px(c: Color) -> u32 {
        0xFF00_0000 | u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b)
    }

    fn band_h(v: Variant) -> i32 {
        if v == Variant::Blue { 25 } else { 23 }
    }

    fn header(v: Variant, ptr: Interaction, open: bool, s: i32) -> Canvas {
        let text = TextRenderer::load(&FontConfig::default());
        let theme = blue_theme(v).scaled(s);
        let p = theme.paint();
        let band = Rect::new(0, 0, BAND_W, band_h(v)).scaled(s);
        let mut c = Canvas::new(band.width as u32, band.height as u32);
        c.fill_rect(c.bounds(), SENTINEL);
        draw_header(&mut c, &text, &p, band, band, "", open, ptr, 11 * s as u32);
        c
    }

    #[test]
    fn a_blue_title_band_lights_its_fold_button() {
        for v in Variant::ALL {
            let s = v.scheme();
            let rest = px(s.task_collapse.mark.unwrap());
            let lit = px(s.task_collapse_hot.mark.unwrap());
            let apex = (BAND_W - 24 + 9, 7);
            let c = header(v, Interaction::Idle, true, 1);
            assert_eq!(c.get(apex.0, apex.1), rest, "{v:?} glyph at rest");
            let hot = header(v, Interaction::Hot, true, 1);
            assert_eq!(hot.get(apex.0, apex.1), lit, "{v:?} glyph lit");
            assert!(hot == header(v, Interaction::Pressed, true, 1), "{v:?} held draws lit");
            let shut = header(v, Interaction::Idle, false, 1);
            assert_eq!(shut.get(BAND_W - 24 + 6, 8), rest, "{v:?} unfold glyph");
            assert_ne!(shut.get(apex.0, apex.1), rest, "{v:?} no apex folded");
        }
    }

    #[test]
    fn a_blue_fold_button_at_scale_2_keeps_its_own_width() {
        for v in Variant::ALL {
            let two = header(v, Interaction::Idle, true, 2);
            let theme = blue_theme(v).scaled(2);
            let st = theme.look.style().expect("Blue has a style");
            let mut band = Canvas::new(two.width, two.height);
            band.fill_rect(band.bounds(), SENTINEL);
            let r = Rect::new(0, 0, BAND_W, band_h(v)).scaled(2);
            st.draw(&mut band, r, Part::TaskGroupHeader, State::Normal, 2);
            let x0 = 2 * (BAND_W - 24);
            for y in 0..two.height as i32 {
                for x in 0..x0 {
                    assert_eq!(two.get(x, y), band.get(x, y), "{v:?} ({x}, {y})");
                }
            }
            assert!(
                (x0..two.width as i32).any(|x| two.get(x, 14) != band.get(x, 14)),
                "{v:?} the button draws over the band's end"
            );
        }
    }

    #[test]
    fn blue_titles_and_links_take_their_inks_lit_lighter() {
        for v in Variant::ALL {
            let i = v.scheme().inks;
            let theme = blue_theme(v);
            let p = theme.paint();
            let st = p.look.style().expect("Blue has a style");
            for (state, want) in [(State::Normal, i.task_title), (State::Hot, i.task_title_hot)] {
                assert_eq!(
                    st.text_color(Part::TaskGroupHeader, state),
                    Some(want),
                    "{v:?} {state:?} title"
                );
            }
            assert_eq!(link_ink(&p, true, false), i.task_link, "{v:?}");
            assert_eq!(link_ink(&p, true, true), i.task_link_hot, "{v:?}");
            assert_eq!(link_ink(&p, false, true), p.cs.gray_text, "{v:?} dead link");
            let light_titles =
                !matches!(v, Variant::Blue | Variant::Olive | Variant::Silver | Variant::Steel);
            assert_eq!(i.task_title != i.task_link, light_titles, "{v:?}");
        }
        let classic_theme = theme_for(Interface::Classic);
        let classic = classic_theme.paint();
        assert_eq!(link_ink(&classic, true, true), classic.cs.window_text);
    }

    #[test]
    fn a_blue_pane_lays_its_groups_out_at_its_own_sizes() {
        let text = TextRenderer::load(&FontConfig::default());
        let tp = TaskPane {
            sections: vec![Section::links("Tasks", vec![Row::new("Go", None)])],
            ..Default::default()
        };
        for v in Variant::ALL {
            let h = band_h(v);
            let theme = blue_theme(v);
            let r = Rect::new(0, 0, 200, 300);
            let lay = taskpane::layout(&tp, &text, 11, r, &theme.look.controls_at_100());
            assert_eq!(lay.headers[0], Rect::new(13, 12, 185, h), "{v:?}");
            assert_eq!(lay.bodies[0].y, 12 + h, "{v:?}");
            assert_eq!(lay.back, Rect::new(1, 0, 199, 299), "{v:?}");
        }
    }

    #[test]
    fn a_blue_fold_mark_grows_with_the_text() {
        let text = TextRenderer::load(&FontConfig::default());
        for v in Variant::ALL {
            let size = |pct: u32, s: i32| {
                let theme = blue_theme(v).with_text_size(pct).scaled(s);
                let img = theme.look.style().unwrap().part(Part::TaskCollapseMark).unwrap().clone();
                let f = img.frame(State::Normal);
                (f.width / img.scale, f.height / img.scale)
            };
            assert_eq!(size(100, 1), (24, band_h(v)), "{v:?} at 100%");
            let (w, h) = size(200, 1);
            assert!(w >= 40 && h > 2 * band_h(v) - 10, "{v:?} grown to {w}x{h}");
            assert_eq!(size(200, 2), (w, h), "{v:?} the same size at scale 2");
            assert_eq!(
                blue_theme(v)
                    .scaled(2)
                    .with_text_size(200)
                    .look
                    .style()
                    .unwrap()
                    .part(Part::TaskCollapseMark)
                    .unwrap()
                    .scale,
                2,
                "{v:?} grown at the scale it was asked at"
            );

            let ink = |pct: u32| {
                let theme = blue_theme(v).with_text_size(pct);
                let p = theme.paint();
                let band = Rect::new(0, 0, BAND_W, theme.text.len(band_h(v)));
                let mut c = Canvas::new(band.width as u32, band.height as u32);
                draw_header(&mut c, &text, &p, band, band, "", true, Interaction::Idle, 11);
                let mark = px(v.scheme().task_collapse.mark.unwrap());
                (0..c.height as i32)
                    .flat_map(|y| (0..c.width as i32).map(move |x| (x, y)))
                    .filter(|&(x, y)| c.get(x, y) == mark)
                    .count()
            };
            assert!(
                ink(200) > 2 * ink(100),
                "{v:?} the chevrons grow: {} vs {}",
                ink(200),
                ink(100)
            );

            let theme = blue_theme(v).with_text_size(200).scaled(2);
            let img = theme.look.style().unwrap().part(Part::TaskCollapseMark).unwrap().clone();
            let partial = (img.atlas.pixels.iter()).any(|&p| (1..255).contains(&(p >> 24)));
            assert!(partial, "{v:?} anti-aliased edges at scale 2");
        }
    }
}
