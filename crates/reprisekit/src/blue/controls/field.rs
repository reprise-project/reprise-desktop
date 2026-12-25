//! The field frame's [`Part::EditBorder`] atlas: a 1 px line with square corners, then a ring
//! inside it, clear in Normal so the caller's fill runs up to the line. Focus shows as the caret
//! alone. A scheme with a `list_border` (silver, steel) gives list boxes, views and combo boxes
//! [`Part::ListBorder`] instead.

use crate::blue::Tone;
use crate::blue::scheme::Face;
use crate::raster::{Canvas, Insets, Rect};
use crate::style::{Layout, Part, PartImage, State};

pub(super) fn parts(v: Tone) -> Vec<(Part, PartImage)> {
    let s = v.scheme();
    let mut parts =
        vec![(Part::EditBorder, border(&s.edit_border.normal, &s.edit_border.disabled))];
    if let Some(list) = &s.list_border {
        parts.push((Part::ListBorder, border(&list.normal, &list.disabled)));
    }
    parts
}

/// The Normal frame, `normal`'s line, over the greyed combo box's frame,
/// `greyed`'s line round its inner ring.
fn border(normal: &Face, greyed: &Face) -> PartImage {
    let mut a = Canvas::new(5, 10);
    a.ring_t(Rect::new(0, 0, 5, 5), normal.rim, normal.rim, 1);
    a.ring_t(Rect::new(0, 5, 5, 5), greyed.rim, greyed.rim, 1);
    a.ring_t(Rect::new(1, 6, 3, 3), greyed.inner, greyed.inner, 1);
    PartImage {
        border_only: true,
        ..PartImage::new(a, &[State::Normal, State::Disabled], Layout::Vertical)
            .sizing(Insets::new(2, 2, 2, 2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;

    fn part(v: Tone, p: Part) -> Option<PartImage> {
        parts(v).into_iter().find(|(q, _)| *q == p).map(|(_, img)| img)
    }

    fn px(img: &PartImage, state: State, x: i32, y: i32) -> u32 {
        let f = img.frame(state);
        img.atlas.get(f.x + x, f.y + y)
    }

    #[test]
    fn only_silver_and_steel_line_their_lists_apart() {
        for v in Tone::ALL {
            if !matches!(v.variant, Variant::Silver | Variant::Steel) {
                assert!(part(v, Part::ListBorder).is_none(), "{v:?}");
            }
        }
        let s = Variant::Silver.scheme();
        let list = s.list_border.as_ref().unwrap().normal.rim.argb();
        assert_ne!(list, s.edit_border.normal.rim.argb(), "the edit line differs");
        let img = part(Variant::Silver.into(), Part::ListBorder).unwrap();
        assert_eq!(px(&img, State::Normal, 0, 0), list);
        assert_eq!(px(&img, State::Normal, 4, 2), list);
    }
}
