//! The Views button's icon, for a host whose icon theme has none of its own: 24x24 for Explorer's
//! big toolbar, 16x16 for the file dialog's small one.

use crate::art::icons;
use crate::raster::Canvas;

/// `px` logical px across: the big strip's icon grown with the text, box-resampled from the whole
/// multiple of 24 px at or above it.
pub fn draw24_grown(px: i32, scale: i32) -> Canvas {
    let s = scale.max(1);
    let dev = px.max(1) * s;
    let k = (dev + 23) / 24;
    let art = icons::VIEWS_24.canvas_at(k).at_scale(1);
    let sized = if dev == 24 * k { art } else { art.resample_box(dev as u32, dev as u32) };
    sized.at_scale(s)
}

/// The small strip's icon grown with the text: 16 px at the whole multiple nearest `px`.
pub fn draw16_near(px: i32) -> Canvas {
    icons::VIEWS_16.canvas_at(((px + 8) / 16).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grown_big_icon_is_as_wide_as_asked_and_the_24_px_one_at_100() {
        let at100 = draw24_grown(24, 1);
        assert_eq!((at100.width, at100.scale()), (24, 1));
        assert_eq!(at100.pixels, icons::VIEWS_24.canvas().pixels, "the 24 px art itself at 100%");
        let grown = draw24_grown(37, 1);
        assert_eq!((grown.width, grown.height), (37, 37));
        let inked = |x: &i32| (0..37).any(|y| grown.get(*x, y) >> 24 != 0);
        let (x0, x1) = ((0..37).find(inked).unwrap(), (0..37).rev().find(inked).unwrap());
        assert!(x1 - x0 >= 29, "the window spans the grown icon, got {x0}..={x1}");
        let doubled = draw24_grown(24, 2);
        assert_eq!((doubled.width, doubled.device_size()), (24, (48, 48)));
        assert_eq!(draw24_grown(37, 2).device_size(), (74, 74));
    }
}
