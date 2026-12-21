//! A page's turn: the quarter turns clockwise the viewer shows every page of a document at. The
//! renderer draws the page turned ([`Turn::affine`]); a page's text stays in the upright page's
//! points, and [`Turn::point`] and [`Turn::back`] carry a point between the two.

/// Quarter turns clockwise, 0 to 3.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Turn(u8);

impl Turn {
    pub const UP: Turn = Turn(0);

    /// `quarters` quarter turns clockwise, whole turns dropped.
    pub fn new(quarters: u8) -> Turn {
        Turn(quarters % 4)
    }

    pub fn quarters(self) -> u8 {
        self.0
    }

    /// A quarter turn more clockwise.
    pub fn right(self) -> Turn {
        Turn::new(self.0 + 1)
    }

    /// A quarter turn more counterclockwise.
    pub fn left(self) -> Turn {
        Turn::new(self.0 + 3)
    }

    /// The size an upright page of `size` points shows at.
    pub fn size(self, (w, h): (f32, f32)) -> (f32, f32) {
        match self.0 % 2 {
            0 => (w, h),
            _ => (h, w),
        }
    }

    /// Point `(x, y)` of an upright page of `size` points, on the page turned.
    pub fn point(self, (w, h): (f32, f32), (x, y): (f32, f32)) -> (f32, f32) {
        match self.0 {
            0 => (x, y),
            1 => (h - y, x),
            2 => (w - x, h - y),
            _ => (y, w - x),
        }
    }

    /// Point `(x, y)` of the turned page, on an upright page of `size` points.
    pub fn back(self, size: (f32, f32), p: (f32, f32)) -> (f32, f32) {
        Turn::new(4 - self.0).point(self.size(size), p)
    }

    /// Box `b` (left, top, right, bottom) of an upright page of `size` points, on the page
    /// turned.
    pub fn boxed(self, size: (f32, f32), b: [f32; 4]) -> [f32; 4] {
        let (x0, y0) = self.point(size, (b[0], b[1]));
        let (x1, y1) = self.point(size, (b[2], b[3]));
        [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)]
    }

    /// Box `b` of the turned page, on an upright page of `size` points.
    pub fn boxed_back(self, size: (f32, f32), b: [f32; 4]) -> [f32; 4] {
        Turn::new(4 - self.0).boxed(self.size(size), b)
    }

    /// [`Turn::point`] as an affine map `[a, b, c, d, e, f]`: x' = a x + c y + e,
    /// y' = b x + d y + f.
    pub fn affine(self, (w, h): (f32, f32)) -> [f64; 6] {
        let (w, h) = (f64::from(w), f64::from(h));
        match self.0 {
            0 => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            1 => [0.0, 1.0, -1.0, 0.0, h, 0.0],
            2 => [-1.0, 0.0, 0.0, -1.0, w, h],
            _ => [0.0, -1.0, 1.0, 0.0, 0.0, w],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LETTER: (f32, f32) = (612.0, 792.0);

    #[test]
    fn a_turn_right_takes_the_top_left_corner_to_the_top_right() {
        let t = Turn::UP.right();
        assert_eq!(t.size(LETTER), (792.0, 612.0));
        assert_eq!(t.point(LETTER, (0.0, 0.0)), (792.0, 0.0));
        assert_eq!(
            t.point(LETTER, (0.0, 792.0)),
            (0.0, 0.0),
            "the foot goes left"
        );
        assert_eq!(Turn::UP.left().point(LETTER, (0.0, 0.0)), (0.0, 612.0));
        assert_eq!(
            Turn::UP.right().right().point(LETTER, (0.0, 0.0)),
            (612.0, 792.0)
        );
    }

    #[test]
    fn four_turns_either_way_come_back_upright() {
        let (mut r, mut l) = (Turn::UP, Turn::UP);
        for _ in 0..4 {
            (r, l) = (r.right(), l.left());
        }
        assert_eq!((r, l), (Turn::UP, Turn::UP));
        assert_eq!(Turn::UP.right().left(), Turn::UP);
    }

    #[test]
    fn back_undoes_each_turn_and_the_affine_map_agrees() {
        let p = (100.0, 30.0);
        for q in 0..4 {
            let t = Turn::new(q);
            let on = t.point(LETTER, p);
            assert_eq!(t.back(LETTER, on), p, "{t:?}");
            let [a, b, c, d, e, f] = t.affine(LETTER);
            let (x, y) = (f64::from(p.0), f64::from(p.1));
            let mapped = ((a * x + c * y + e) as f32, (b * x + d * y + f) as f32);
            assert_eq!(mapped, on, "{t:?}");
            let bx = [100.0, 30.0, 150.0, 40.0];
            assert_eq!(t.boxed_back(LETTER, t.boxed(LETTER, bx)), bx, "{t:?}");
        }
    }
}
