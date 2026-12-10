use crate::look::widgets;
use crate::overview::{Cell, ICON_GAP, ICON_PX, OverviewLayout, STAND_IN_PX, assist_panel};
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::text::{Align, TextRenderer};
use crate::theme::Theme;

pub fn draw(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    layout: &OverviewLayout,
    cells: &[Cell],
    lit: Option<usize>,
    hot: Option<usize>,
) {
    let p = theme.paint();
    let cs = &theme.colors;
    let s = layout.scale.max(1);
    let size = theme.fonts.size_px * s as u32;
    let panel = assist_panel((layout.area.width, layout.area.height), s);
    widgets::draw_well(canvas, &p, panel, EdgeStyle::ButtonSunken);
    let mut fallback: Option<Canvas> = None;
    for (i, c) in cells.iter().enumerate().take(layout.cells.len()) {
        let (row, pic) = (layout.titles[i], layout.pictures[i]);
        let on = hot == Some(i) || lit == Some(i);
        let (bg, fg) = if on {
            (cs.hilight, cs.hilight_text)
        } else {
            (cs.button_face, cs.button_text)
        };
        canvas.fill_rect(row, bg);
        if c.picture.is_none() {
            canvas.fill_rect(pic, cs.button_shadow);
            let icon = match c.stand_in {
                Some(icon) => icon,
                None => {
                    &*fallback.get_or_insert_with(|| crate::icon::fallback(theme, STAND_IN_PX * s))
                }
            };
            let (w, h) = (icon.width as i32, icon.height as i32);
            canvas.blit_over(
                pic.x + (pic.width - w) / 2,
                pic.y + (pic.height - h) / 2,
                icon,
            );
        }
        let close = layout.assist_close(i).filter(|_| hot == Some(i));
        let mut x = row.x + 8 * s;
        if let Some(icon) = c.icon {
            canvas.blit_over(x, row.y + (row.height - icon.height as i32) / 2, icon);
            x += (ICON_PX + ICON_GAP) * s;
        }
        let end = close.map_or(row.right() - 8 * s, |b| b.x - 4 * s);
        if let Some(title) = text.ellipsize_showing(c.title, end - x, false, size) {
            let at = Rect::new(x, row.y, end - x, row.height);
            text.pinned(title.lang)
                .draw(canvas, at, &title.text, false, fg, Align::Left, size);
        }
        if let Some(b) = close {
            widgets::draw_close_box(canvas, &p, b);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::style::{Part, State};
    use crate::theme::FontConfig;

    #[test]
    fn blue_draws_its_own_close_box_on_the_hot_card() {
        let t = crate::interfaces::theme_for(Interface::Blue);
        let text = TextRenderer::load(&FontConfig::default());
        let l = OverviewLayout::compute_assist(2, Rect::new(0, 0, 480, 400), (960, 800));
        let cells: Vec<Cell> = ["Notepad", "Terminal"]
            .iter()
            .map(|&title| Cell {
                title,
                icon: None,
                picture: None,
                stand_in: None,
            })
            .collect();
        let mut c = Canvas::new(480, 400);
        draw(&mut c, &t, &text, &l, &cells, None, Some(1));
        let b = l.assist_close(1).unwrap();
        let mut want = Canvas::new(b.width as u32, b.height as u32);
        let st = t.look.style().unwrap();
        let whole = want.bounds();
        st.draw(&mut want, whole, Part::CloseButton, State::Normal, 1);
        let (x, y) = (b.width / 2, 3);
        assert_eq!(
            c.get(b.x + x, b.y + y),
            want.get(x, y),
            "Blue's close button"
        );
        assert_ne!(
            c.get(b.x + x, b.y + y),
            t.colors.button_face.argb(),
            "not a grey box"
        );
    }

    /// Twelve cards in a zone `zone` wide and 420 tall, for one screen half 720 x 450.
    pub(crate) fn many_cards(zone: i32) -> (OverviewLayout, Vec<Cell<'static>>) {
        let l = OverviewLayout::compute_assist(12, Rect::new(0, 0, zone, 420), (720, 450));
        let titles = ["hello-01.txt - Notepad", "Untitled - Notepad"];
        let cells = (0..12)
            .map(|i| Cell {
                title: titles[i % 2],
                icon: None,
                picture: None,
                stand_in: None,
            })
            .collect();
        (l, cells)
    }

    #[test]
    fn a_card_too_narrow_for_two_letters_of_its_title_shows_none() {
        crate::pins::fonts();
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue] {
            let base = crate::interfaces::theme_for(i);
            let text = TextRenderer::load(&base.fonts);
            for (zone, titled) in [(140, false), (960, true)] {
                let (l, cells) = many_cards(zone);
                for s in [1, 2] {
                    let (t, l) = (base.scaled(s), l.scaled(s));
                    let mut c = Canvas::new((zone * s) as u32, (420 * s) as u32);
                    draw(&mut c, &t, &text, &l, &cells, None, None);
                    let ink = t.colors.button_text.argb();
                    let r = l.titles[0];
                    let inked =
                        (r.y..r.bottom()).any(|y| (r.x..r.right()).any(|x| c.get(x, y) == ink));
                    assert_eq!(inked, titled, "{i:?} {zone} {s}: a title in the header");
                    got.push((format!("{i:?} {zone} {s}"), crate::pins::fnv(&c)));
                }
            }
        }
        crate::pins::check("controls/snap_assist_narrow", &got);
    }

    #[test]
    fn classic_draws_a_sunken_well_and_lights_the_hot_card() {
        let t = Theme::default();
        let cs = &t.colors;
        let text = TextRenderer::load(&FontConfig::default());
        let zone = Rect::new(0, 0, 480, 400);
        let l = OverviewLayout::compute_assist(2, zone, (960, 800));
        let cells: Vec<Cell> = ["Notepad", "Terminal"]
            .iter()
            .map(|&title| Cell {
                title,
                icon: None,
                picture: None,
                stand_in: None,
            })
            .collect();
        let mut c = Canvas::new(480, 400);
        draw(&mut c, &t, &text, &l, &cells, None, Some(1));
        assert_eq!(c.get(5, 5) >> 24, 0, "the 13 px margin is clear");
        assert_eq!(
            c.get(13, 13),
            cs.button_shadow.argb(),
            "the well's sunken edge"
        );
        let h = l.titles[1];
        assert_eq!(c.get(h.x + 2, h.y + 2), cs.hilight.argb(), "the hot header");
        let inks = |r: Rect| {
            let mut seen = std::collections::HashSet::new();
            for y in r.y..r.bottom() {
                for x in r.x..r.right() {
                    seen.insert(c.get(x, y));
                }
            }
            seen
        };
        let (unlit, lit) = (inks(l.titles[0]), inks(h));
        assert!(
            unlit.contains(&cs.button_text.argb()) && !unlit.contains(&cs.hilight.argb()),
            "the unlit header's title is button text on no highlight"
        );
        assert!(
            lit.contains(&cs.hilight_text.argb()),
            "the hot header's title is highlight text"
        );
        let x = l.assist_close(1).unwrap();
        assert_ne!(
            c.get(x.x + x.width / 2, x.y + x.height / 2),
            cs.hilight.argb(),
            "the close box"
        );
    }
}
