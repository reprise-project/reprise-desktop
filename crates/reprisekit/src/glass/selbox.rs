//! Glass's selection box: the marquee and the drag target's outline.

use crate::style::SelectionBox;
use crate::theme::Color;

pub const BOX: SelectionBox = SelectionBox {
    border: Color::rgb(0x33, 0x99, 0xFF),
    fill: Color::rgb(0x00, 0x66, 0xCC),
    alpha: 70,
};

#[cfg(test)]
mod tests {
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::look::widgets::draw_marquee;
    use crate::raster::{Canvas, Rect};
    use crate::theme::Color;

    #[test]
    fn the_fill_tints_each_device_pixel_on_a_scale_2_canvas() {
        let theme = theme_for(Interface::Glass);
        let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(255, 255, 255));
        let mut c = Canvas::with_scale(60, 40, 2);
        c.in_device_px(|c| {
            for y in 0..80 {
                for x in 0..120 {
                    c.put(x, y, if (x + y) % 2 == 0 { black } else { white });
                }
            }
        });
        draw_marquee(&mut c, &theme.paint(), Rect::new(10, 5, 30, 20), Color::rgb(0, 0, 0));
        let dw = c.device_size().0 as usize;
        for y in 2 * 6..2 * 24 {
            for x in 2 * 11..2 * 39 {
                let want = if (x + y) % 2 == 0 { 0xFF00_1C38 } else { 0xFFB9_D5F1 };
                assert_eq!(
                    c.pixels[y * dw + x],
                    want,
                    "device pixel ({x}, {y}) tinted over its own checker"
                );
            }
        }
    }

    /// A box two px across is all line.
    #[test]
    fn the_box_as_rects_tiles_it() {
        let r = Rect::new(20, 150, 380, 250);
        let rects = super::BOX.rects(r, 1);
        assert_eq!(rects[0], (Rect::new(21, 151, 378, 248), super::BOX.fill, 70), "the fill");
        assert_eq!(rects[1].0, Rect::new(20, 150, 380, 1), "top");
        assert_eq!(rects[2].0, Rect::new(20, 399, 380, 1), "bottom");
        assert_eq!(rects[3].0, Rect::new(20, 151, 1, 248), "left");
        assert_eq!(rects[4].0, Rect::new(399, 151, 1, 248), "right");
        assert!(rects[1..].iter().all(|q| q.1 == super::BOX.border && q.2 == 255));
        let area: i32 = rects.iter().map(|(q, _, _)| q.width * q.height).sum();
        assert_eq!(area, 380 * 250);
        let thin = super::BOX.rects(Rect::new(0, 0, 2, 9), 1);
        assert!(thin.iter().all(|q| q.2 == 255), "no room for a fill: {thin:?}");
        assert_eq!(thin.iter().map(|(q, _, _)| q.width * q.height).sum::<i32>(), 18);
    }

    #[test]
    fn dark_glass_keeps_the_box() {
        let theme = crate::interfaces::theme_with(
            Interface::Glass,
            crate::blue::Variant::Blue,
            false,
            &crate::glass::Settings { mode: crate::glass::Mode::Dark, ..Default::default() },
        );
        assert_eq!(theme.look.style().and_then(|s| s.selection_box), Some(super::BOX));
    }
}
