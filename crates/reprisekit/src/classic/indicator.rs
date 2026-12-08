//! The keyboard layout cell: the layout's short name on a highlighted square.

use crate::raster::Canvas;
use crate::text::{Align, TextRenderer};
use crate::theme::ColorScheme;

pub fn draw_layout(
    text: &TextRenderer,
    cs: &ColorScheme,
    label: &str,
    px: i32,
    size_px: u32,
) -> Canvas {
    let px = px.max(8);
    let mut c = Canvas::new(px as u32, px as u32);
    let r = c.bounds();
    c.fill_rect(r, cs.hilight);
    text.draw(
        &mut c,
        r,
        label,
        false,
        cs.hilight_text,
        Align::Center,
        size_px,
    );
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_square_carries_its_short_name() {
        crate::pins::fonts();
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let cs = ColorScheme::default();
        let c = draw_layout(&text, &cs, "EN", 16, 11);
        const EN: [&str; 16] = [
            "................",
            "................",
            "................",
            "................",
            ".#####.##...#...",
            ".#.....##...#...",
            ".#.....#.#..#...",
            ".####..#.#..#...",
            ".#.....#..#.#...",
            ".#.....#..#.#...",
            ".#.....#...##...",
            ".#####.#...##...",
            "................",
            "................",
            "................",
            "................",
        ];
        for (y, row) in EN.iter().enumerate() {
            let got: String = (0..16)
                .map(|x| {
                    let p = c.get(x, y as i32);
                    if p == cs.hilight_text.argb() {
                        '#'
                    } else {
                        assert_eq!(p, cs.hilight.argb(), "({x}, {y}) is text or the square");
                        '.'
                    }
                })
                .collect();
            assert_eq!(&got, row, "row {y}");
        }
    }

    #[test]
    fn a_scale_2_layout_square_fills_its_32_px() {
        let text = TextRenderer::load(&crate::theme::FontConfig::default());
        let cs = ColorScheme::default();
        let c = draw_layout(&text, &cs, "HU", 32, 22);
        assert_eq!((c.width, c.height), (32, 32));
        assert_eq!(c.get(0, 0), cs.hilight.argb());
        assert_eq!(c.get(31, 31), cs.hilight.argb());
    }
}
