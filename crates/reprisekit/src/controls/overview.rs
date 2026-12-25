//! The window overview drawn flat in Classic: no bevels and no shading.

use crate::raster::{Canvas, Rect};
use crate::text::TextRenderer;
use crate::theme::Theme;

pub use crate::overview::*;

const FRAME: i32 = 2;

/// `layout` is in device px and `canvas` covers its area, clear; `cells[i]` is window `i`.
pub fn draw(
    canvas: &mut Canvas,
    theme: &Theme,
    text: &TextRenderer,
    layout: &OverviewLayout,
    cells: &[Cell],
    selected: usize,
    hot: Option<usize>,
) {
    let cs = &theme.colors;
    let on_dim = crate::schemes::on_dim(cs);
    let hot_line = match crate::schemes::is_high_contrast(cs) {
        true => on_dim,
        false => cs.button_shadow,
    };
    let s = layout.scale.max(1);
    let size = theme.text_px_at(s);
    let mut fallback: Option<Canvas> = None;
    for (i, c) in cells.iter().enumerate().take(layout.cells.len()) {
        let (cell, pic, row) = (layout.cells[i], layout.pictures[i], layout.titles[i]);
        if i == selected {
            frame(canvas, cell, s, on_dim);
            let inner = cell.inset(s);
            frame(canvas, inner, FRAME * s, cs.hilight);
            canvas.fill_rect(
                Rect::new(inner.x, row.y, inner.width, inner.bottom() - row.y),
                cs.hilight,
            );
        } else if hot == Some(i) {
            frame(canvas, cell, s, hot_line);
        }
        if c.picture.is_none() {
            canvas.fill_rect(pic, cs.button_face);
            let icon = match c.stand_in {
                Some(icon) => icon,
                None => {
                    &*fallback.get_or_insert_with(|| crate::icon::fallback(theme, STAND_IN_PX * s))
                }
            };
            let (w, h) = (icon.width as i32, icon.height as i32);
            canvas.blit_over(pic.x + (pic.width - w) / 2, pic.y + (pic.height - h) / 2, icon);
        }
        let (ix, tx, title) = title_run(
            row,
            c.title,
            s,
            c.icon.is_some(),
            |t| text.pinned(t.lang).measure(&t.text, false, size),
            |t, w| text.ellipsize(t, w, false, size),
        );
        if let Some(icon) = c.icon {
            canvas.blit_over(ix, row.y + (row.height - icon.height as i32) / 2, icon);
        }
        if let Some(base) = text.baseline(row, false, size) {
            (text.pinned(title.lang)).draw_run(
                canvas,
                tx,
                base,
                row,
                &title.text,
                false,
                if i == selected { cs.hilight_text } else { on_dim },
                size,
            );
        }
    }
}

fn frame(canvas: &mut Canvas, r: Rect, t: i32, color: crate::theme::Color) {
    canvas.fill_rect(Rect::new(r.x, r.y, r.width, t), color);
    canvas.fill_rect(Rect::new(r.x, r.bottom() - t, r.width, t), color);
    canvas.fill_rect(Rect::new(r.x, r.y, t, r.height), color);
    canvas.fill_rect(Rect::new(r.right() - t, r.y, t, r.height), color);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{Color, FontConfig};

    fn sample_in(
        theme: &Theme,
        text: &TextRenderer,
        selected: usize,
        hot: Option<usize>,
        scale: i32,
    ) -> (Canvas, OverviewLayout) {
        let l = OverviewLayout::compute(3, Rect::new(0, 0, 1280, 720), 0).scaled(scale);
        let red = Color::rgb(255, 0, 0);
        let mut icon = Canvas::new((ICON_PX * scale) as u32, (ICON_PX * scale) as u32);
        icon.fill_rect(icon.bounds(), red);
        let cells = [
            Cell {
                title: "Terminal",
                icon: Some(&icon),
                picture: Some(l.pictures[0]),
                stand_in: None,
            },
            Cell { title: "Notepad", icon: None, picture: None, stand_in: None },
            Cell {
                title: "Explorer",
                icon: Some(&icon),
                picture: Some(l.pictures[2]),
                stand_in: None,
            },
        ];
        let mut c = Canvas::new(l.area.width as u32, l.area.height as u32);
        draw(&mut c, theme, text, &l, &cells, selected, hot);
        (c, l)
    }

    #[test]
    fn every_line_and_title_stands_out_from_the_dim_under_high_contrast() {
        // The lightest the dim gets: over a white screen.
        let v = ((1.0 - DIM[3]) * 255.0).round() as u8;
        let dim = Color::rgb(v, v, v);
        let text = TextRenderer::load(&FontConfig::default());
        for contrast in crate::glass::contrast::Contrast::ALL {
            let theme = Theme { colors: contrast.colors(), ..Theme::default() };
            let (c, l) = sample_in(&theme, &text, 0, Some(2), 1);
            let (picked, hot) = (l.cells[0], l.cells[2]);
            for (what, r) in [("picked", picked), ("hot", hot)] {
                let [_, r, g, b] = c.get(r.x, r.y + 20).to_be_bytes();
                let ratio = Color::rgb(r, g, b).contrast(dim);
                assert!(ratio >= 3.0, "{contrast:?} {what}: {ratio:.1}:1");
            }
            let row = l.titles[1];
            let ink = crate::schemes::on_dim(&theme.colors);
            assert!(ink.contrast(dim) >= 3.0, "{contrast:?} title");
            assert!(
                (row.y..row.bottom())
                    .any(|y| (row.x..row.right()).any(|x| c.get(x, y) == ink.argb())),
                "{contrast:?}: the title is drawn in it"
            );
        }
    }

    #[test]
    fn the_overview_pins_in_classic_and_under_high_contrast_at_scale_1_and_2() {
        crate::pins::fonts();
        let text = TextRenderer::load(&FontConfig::default());
        let mut got = Vec::new();
        let contrasts = crate::glass::contrast::Contrast::ALL
            .map(|c| (format!("{c:?}"), Theme { colors: c.colors(), ..Theme::default() }));
        for (name, theme) in [("Classic".into(), Theme::default())].into_iter().chain(contrasts) {
            for scale in [1, 2] {
                let (c, _) = sample_in(&theme, &text, 0, Some(2), scale);
                got.push((format!("{name} {scale}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("controls/overview", &got);
    }
}
