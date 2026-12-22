//! Where the picture sits on the window: picture px, device px and logical px.
//!
//! From 100% up a picture px is the zoom in device px, so 100% is one device px at every scale; the
//! picture's top-left sits on a whole device px, so every picture px edge does, and the pointer's
//! device px picks the picture px. Below 100% a device px is a whole number of picture px a side.

use reprisekit::raster::Rect;

/// The whole number of device px nearest a logical px at `d` (at least 1): the scale of the
/// handles, rings and checkerboard drawn on the picture's device px.
pub fn chrome_scale(d: f64) -> i32 {
    (d.round() as i32).max(1)
}

/// How large the picture shows: `p` device px for each `q` picture px, one of the two being 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Zoom {
    pub p: i32,
    pub q: i32,
}

impl Zoom {
    /// `n` device px for each picture px.
    pub const fn times(n: i32) -> Zoom {
        Zoom { p: n, q: 1 }
    }

    /// `n` picture px for each device px.
    pub const fn over(n: i32) -> Zoom {
        Zoom { p: 1, q: n }
    }

    /// To the nearest whole percent.
    pub fn percent(self) -> i32 {
        (100 * self.p + self.q / 2) / self.q
    }
}

impl Ord for Zoom {
    fn cmp(&self, other: &Zoom) -> std::cmp::Ordering {
        (self.p * other.q).cmp(&(other.p * self.q))
    }
}

impl PartialOrd for Zoom {
    fn partial_cmp(&self, other: &Zoom) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Map {
    /// Device px per logical px.
    pub d: f64,
    pub zoom: Zoom,
    /// The picture's top-left, device px.
    pub origin: (i32, i32),
}

impl Map {
    /// The picture at `zoom` with its top-left at logical `origin`.
    pub fn new(d: f64, zoom: Zoom, origin: (i32, i32)) -> Map {
        let at = |v: i32| (f64::from(v) * d).round() as i32;
        Map {
            d,
            zoom,
            origin: (at(origin.0), at(origin.1)),
        }
    }

    /// Logical px per picture px.
    pub fn unit(&self) -> f64 {
        f64::from(self.zoom.p) / (f64::from(self.zoom.q) * self.d)
    }

    /// The device px under logical point `at`.
    pub fn device(&self, (x, y): (f64, f64)) -> (i32, i32) {
        ((x * self.d).floor() as i32, (y * self.d).floor() as i32)
    }

    /// The picture px holding device px `(x, y)`, or the first one in it below 100%; off the
    /// picture too.
    pub fn picture_of(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let Zoom { p, q } = self.zoom;
        (
            (x - self.origin.0).div_euclid(p) * q,
            (y - self.origin.1).div_euclid(p) * q,
        )
    }

    /// The picture px under logical point `at`, off the picture too.
    pub fn picture_at(&self, at: (f64, f64)) -> (i32, i32) {
        self.picture_of(self.device(at))
    }

    /// The device px picture rect `r` touches.
    pub fn device_rect(&self, r: Rect) -> Rect {
        let Zoom { p, q } = self.zoom;
        let from = |v: i32| v.div_euclid(q) * p;
        let to = |v: i32| (v + q - 1).div_euclid(q) * p;
        let (x, y) = (from(r.x), from(r.y));
        Rect::new(
            self.origin.0 + x,
            self.origin.1 + y,
            to(r.right()) - x,
            to(r.bottom()) - y,
        )
    }

    /// Picture rect `r` in logical px, its edges rounded to the nearest.
    pub fn logical_rect(&self, r: Rect) -> Rect {
        let dr = self.device_rect(r);
        let at = |v: i32| (f64::from(v) / self.d).round() as i32;
        let (x, y) = (at(dr.x), at(dr.y));
        Rect::new(x, y, at(dr.right()) - x, at(dr.bottom()) - y)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
    const ZOOMS: [i32; 3] = [1, 2, 4];

    #[test]
    fn a_picture_px_is_the_zoom_in_device_px_at_every_scale() {
        for zoom in ZOOMS {
            let at = |d| Map::new(d, Zoom::times(zoom), (0, 0)).zoom.p;
            assert_eq!(SCALES.map(at), [zoom; 5], "zoom {zoom}");
        }
    }

    /// Each picture px, from a pointer anywhere inside its device px, maps back to itself; its
    /// edges land on whole device px; the device px between two pointer positions hold no gap.
    #[test]
    fn every_picture_px_is_reached_from_inside_it_at_every_scale_and_zoom() {
        for d in SCALES {
            for zoom in ZOOMS {
                for origin in [(0, 0), (7, 7), (-5, -5)] {
                    let m = Map::new(d, Zoom::times(zoom), origin);
                    for px in -2..12 {
                        let r = m.device_rect(Rect::new(px, px, 1, 1));
                        assert_eq!(r.width, m.zoom.p, "d {d} zoom {zoom}");
                        for dev in [r.x, r.x + r.width / 2, r.right() - 1] {
                            // The middle of the device px, in logical px.
                            let fine = (f64::from(dev) + 0.5) / d;
                            assert_eq!(
                                m.picture_at((fine, fine)),
                                (px, px),
                                "d {d} zoom {zoom} origin {origin:?} picture px {px} device {dev}",
                            );
                        }
                        let l = m.logical_rect(Rect::new(px, px, 1, 1));
                        let unit = m.unit();
                        assert!(
                            (f64::from(l.width) - unit).abs() <= 1.0,
                            "d {d} zoom {zoom}: logical width {} near {unit}",
                            l.width,
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn at_scale_1_the_mapping_is_the_zoom_in_logical_px() {
        for zoom in ZOOMS {
            let m = Map::new(1.0, Zoom::times(zoom), (10, 20));
            for x in 0..40_i32 {
                let want = ((x - 10).div_euclid(zoom), (x - 20).div_euclid(zoom));
                assert_eq!(m.picture_at((f64::from(x), f64::from(x))), want);
            }
            let r = Rect::new(2, 3, 4, 5);
            let z = zoom;
            assert_eq!(
                m.logical_rect(r),
                Rect::new(10 + 2 * z, 20 + 3 * z, 4 * z, 5 * z)
            );
        }
    }

    #[test]
    fn at_scale_2_a_picture_px_at_100_percent_is_half_a_logical_px() {
        let m = Map::new(2.0, Zoom::times(1), (10, 20));
        assert_eq!(m.picture_at((10.25, 20.25)), (0, 0));
        assert_eq!(m.picture_at((10.75, 20.75)), (1, 1));
        assert_eq!(
            m.logical_rect(Rect::new(0, 0, 8, 6)),
            Rect::new(10, 20, 4, 3)
        );
    }
}
