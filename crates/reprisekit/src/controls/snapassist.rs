use crate::look::widgets;
use crate::overview::{Cell, ICON_GAP, ICON_PX, OverviewLayout, assist_panel, draw_stand_in};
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
    let size = theme.text_px_at(s);
    let panel = assist_panel((layout.area.width, layout.area.height), s);
    widgets::draw_well(canvas, &p, panel, EdgeStyle::ButtonSunken);
    let mut fallback: Option<Canvas> = None;
    for (i, c) in cells.iter().enumerate().take(layout.cells.len()) {
        let (row, pic) = (layout.titles[i], layout.pictures[i]);
        let on = hot == Some(i) || lit == Some(i);
        let (bg, fg) =
            if on { (cs.hilight, cs.hilight_text) } else { (cs.button_face, cs.button_text) };
        canvas.fill_rect(row, bg);
        if c.picture.is_none() {
            canvas.fill_rect(pic, cs.button_shadow);
            draw_stand_in(canvas, theme, c, pic, s, &mut fallback);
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
            text.pinned(title.lang).draw(canvas, at, &title.text, false, fg, Align::Left, size);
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

    /// Twelve cards in a zone `zone` wide and 420 tall, for one screen half 720 x 450.
    pub(crate) fn many_cards(zone: i32) -> (OverviewLayout, Vec<Cell<'static>>) {
        let l = OverviewLayout::compute_assist(12, Rect::new(0, 0, zone, 420), (720, 450));
        let titles = ["hello-01.txt - Notepad", "Untitled - Notepad"];
        let cells = (0..12)
            .map(|i| Cell { title: titles[i % 2], icon: None, picture: None, stand_in: None })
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
        let l = OverviewLayout::compute_assist(2, Rect::new(0, 0, 480, 400), (960, 800));
        let cells = ["Notepad", "Terminal"].map(|title| Cell {
            title,
            icon: None,
            picture: None,
            stand_in: None,
        });
        let theme = Theme::default();
        let mut c = Canvas::new(480, 400);
        draw(&mut c, &theme, &TextRenderer::load(&theme.fonts), &l, &cells, None, Some(1));
        got.push(("Classic the second of two lit".to_string(), crate::pins::fnv(&c)));
        crate::pins::check("controls/snap_assist_narrow", &got);
    }
}
