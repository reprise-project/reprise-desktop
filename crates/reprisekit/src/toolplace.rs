//! Where a tool window (xdg-toplevel-tag `tool-window`) opens: beside its owner's frame where it
//! fits wholly in the work area, tried right, left, above and below, each lined up with the
//! owner's top or left edge; else in the top right corner of the owner's client below its menu
//! bar, so it never covers the caption buttons. The compositor places by these, and an owner
//! reads from them where its tool window may cover it.

use crate::frame::{Chrome, FrameGeometry};
use crate::metrics::ControlMetrics;
use crate::raster::Rect;
use crate::theme::Metrics;

/// The rows at the top of an owner's client the corner skips: the taller of the plain and
/// banded menu bars, as the owner's bar is its own drawing.
pub fn owner_bar(cm: &ControlMetrics) -> i32 {
    cm.menubar.plain.bar_h.max(cm.menubar.banded.bar_h)
}

/// The frame size of a tool window whose client is `client`.
pub fn frame_size(m: &Metrics, client: (i32, i32)) -> (i32, i32) {
    FrameGeometry::layout(m, client.0, client.1, false, Chrome::DIALOG).total
}

/// The first spot beside `owner` (its frame) where a frame of `size` fits inside `area`.
pub fn beside(owner: Rect, size: (i32, i32), area: Rect) -> Option<(i32, i32)> {
    let (w, h) = size;
    [
        (owner.right(), owner.y),
        (owner.x - w, owner.y),
        (owner.x, owner.y - h),
        (owner.x, owner.bottom()),
    ]
    .into_iter()
    .find(|&(x, y)| x >= area.x && y >= area.y && x + w <= area.right() && y + h <= area.bottom())
}

/// Whether every place of an owner frame of `owner` size wholly inside an `area` of that size
/// leaves room beside it for a frame of `size`: false means the tool window may go to the
/// corner.
pub fn room_everywhere(owner: (i32, i32), size: (i32, i32), area: (i32, i32)) -> bool {
    (owner.0 + 2 * size.0 <= area.0 && size.1 <= owner.1)
        || (owner.1 + 2 * size.1 <= area.1 && size.0 <= owner.0)
}

/// The corner a frame of `size` takes in `inner`, the owner's client below its menu bar.
pub fn corner(inner: Rect, size: (i32, i32)) -> Rect {
    Rect::new(inner.right() - size.0, inner.y, size.0, size.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beside_tries_right_left_above_below_then_gives_up() {
        let area = Rect::new(0, 0, 1000, 800);
        let size = (200, 100);
        let at = |x, y, w, h| beside(Rect::new(x, y, w, h), size, area);
        assert_eq!(at(100, 100, 400, 300), Some((500, 100)), "right");
        assert_eq!(at(500, 100, 400, 300), Some((300, 100)), "left");
        assert_eq!(at(100, 300, 850, 300), Some((100, 200)), "above");
        assert_eq!(at(100, 0, 850, 300), Some((100, 300)), "below");
        assert_eq!(at(0, 0, 1000, 800), None, "a frame filling the area");
    }

    #[test]
    fn room_everywhere_needs_a_side_with_room_wherever_the_owner_sits() {
        let area = (1000, 800);
        assert!(room_everywhere((500, 300), (200, 100), area), "beside");
        assert!(
            room_everywhere((900, 500), (200, 100), area),
            "above or below"
        );
        assert!(
            !room_everywhere((700, 700), (200, 100), area),
            "a centred owner has 150 px on each side and 50 above and below"
        );
        assert!(
            !room_everywhere((500, 80), (200, 100), (1000, 250)),
            "a frame taller than its owner leaves the area beside an owner at the bottom"
        );
    }

    #[test]
    fn the_corner_is_the_top_right_of_the_client_below_the_bar() {
        let inner = Rect::new(4, 50, 600, 400);
        assert_eq!(corner(inner, (200, 100)), Rect::new(404, 50, 200, 100));
    }
}
