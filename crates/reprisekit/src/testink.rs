//! Ink measures the drawing tests share.

use crate::raster::{Canvas, Rect};

/// The box of the pixels inside `r` darker than halfway between its darkest and lightest: a
/// glyph's ink on a light face. None where `r` holds no such contrast.
pub(crate) fn dark_box(c: &Canvas, r: Rect) -> Option<Rect> {
    let lum = |p: u32| [16, 8, 0].iter().map(|sh| (p >> sh) & 0xFF).sum::<u32>();
    let all = (r.x..r.right()).flat_map(|x| (r.y..r.bottom()).map(move |y| lum(c.get(x, y))));
    let (lo, hi) = all.fold((u32::MAX, 0), |(lo, hi), l| (lo.min(l), hi.max(l)));
    let dark = |p: u32| hi > lo + 150 && lum(p) < (lo + hi) / 2;
    let mut found: Option<(i32, i32, i32, i32)> = None;
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            if dark(c.get(x, y)) {
                let (x0, y0, x1, y1) = found.unwrap_or((x, y, x, y));
                found = Some((x0.min(x), y0.min(y), x1.max(x), y1.max(y)));
            }
        }
    }
    found.map(|(x0, y0, x1, y1)| Rect::new(x0, y0, x1 + 1 - x0, y1 + 1 - y0))
}
