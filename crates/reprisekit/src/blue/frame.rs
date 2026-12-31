//! Reprise Blue's window frame: the caption band, a maximized window's band, and the side and
//! bottom borders, each drawn from its scheme's [`Face`]s at `d` device pixels per design pixel.

use crate::blue::scheme::{Face, Scheme, stops};
use crate::raster::{Canvas, Fill, Insets};
use crate::shape::{self, Px, Stops, opaque};
use crate::style::{PartImage, State};

/// Design px, as each size here.
pub const FRAME: i32 = 4;
const CAPTION_HEIGHT: i32 = 30;
const DIALOG_CAPTION_HEIGHT: i32 = 29;
pub const MAX_CAPTION_HEIGHT: i32 = 26;
const CAPTION_LEFT: i32 = 28;
const CAPTION_RIGHT: i32 = 36;
const CAPTION_RADIUS: f64 = 7.5;
const BOTTOM_CORNER: i32 = 5;

/// The rows a dialog leaves out, top down.
const DIALOG_CAPTION_DROP: usize = 11;
const DIALOG_BOTTOM_DROP: usize = 1;

/// The caption atlas's stretchable middle, design px; flat along x, so any width works.
const BAND_MIDDLE: i32 = 3;

const SIDE_ROWS: i32 = 4;

const BOTTOM_MIDDLE: i32 = 4;

/// How far (levels) the band's `across` colour one column in from the rim may sit from the face's
/// `inner` colour for that column to count as a light line inside the rim.
const GLINT_MATCH: f64 = 24.0;

fn apart(a: Px, b: Px) -> f64 {
    (0..3).map(|i| (a.1[i] - b.1[i]).abs()).fold(0.0, f64::max)
}

struct Band {
    down: Vec<(f64, Px)>,
    across: Vec<(f64, Px)>,
    rim: Px,
    glint: Option<Px>,
    w: i32,
    h: i32,
    left: i32,
    right: i32,
}

impl Band {
    fn new(f: &Face, w: i32, h: i32, left: i32, right: i32) -> Band {
        let across = stops(f.across);
        let inner = opaque(f.inner);
        let one_in = Stops(&across).at(1.5 / f64::from(w));
        Band {
            down: stops(f.down),
            glint: (apart(one_in, inner) <= GLINT_MATCH).then_some(inner),
            across,
            rim: opaque(f.rim),
            w,
            h,
            left,
            right,
        }
    }

    fn body(&self, x: f64, y: f64) -> Px {
        let w = f64::from(self.w);
        let at = |x: f64| Stops(&self.across).at((x + 0.5) / w);
        let mid = at(f64::from(self.left) + f64::from(BAND_MIDDLE) / 2.0 - 0.5);
        let x = x.clamp(0.0, w - 1.0);
        let shift = if x < f64::from(self.left) || x >= w - f64::from(self.right) {
            let c = at(x);
            [0, 1, 2].map(|i| c.1[i] - mid.1[i])
        } else {
            [0.0; 3]
        };
        let row = Stops(&self.down).at((y + 0.5) / f64::from(self.h));
        (255.0, [0, 1, 2].map(|i| (row.1[i] + shift[i]).clamp(0.0, 255.0)))
    }
}

fn band(faces: [&Face; 2], h: i32, radius: Option<f64>, d: i32) -> PartImage {
    let w = CAPTION_LEFT + BAND_MIDDLE + CAPTION_RIGHT;
    let frames = faces.map(|f| {
        let b = Band::new(f, w, h, CAPTION_LEFT, CAPTION_RIGHT);
        match radius {
            None => shape::draw(w, h, d, |x, y| {
                b.body(shape::centre(x as i32, d), shape::centre(y as i32, d))
            }),
            Some(r) => {
                // The box runs past the band's bottom so only its top corners round.
                let tall = h + r.ceil() as i32 + 2;
                let px = shape::ringed(w, tall, r, 2, d, |x, y, ring| match ring {
                    0 if y < 0.5 && x >= r && x <= f64::from(w) - 1.0 - r => b.body(x, y),
                    0 => b.rim,
                    1 => b.glint.unwrap_or_else(|| b.body(x, y)),
                    _ => b.body(x, y),
                });
                shape::draw(w, h, d, |x, y| px[(y as i32 * w * d + x as i32) as usize])
            }
        }
    });
    PartImage::new(Canvas::stacked(&frames), &[State::Normal, State::Inactive], d)
        .sizing(Insets::new(CAPTION_LEFT, 0, CAPTION_RIGHT, 0))
}

/// Sizing margins along an axis `n` px long that leave out pixel `drop` at `n - 1` px: the
/// nine-grid shrinks them to `drop` and `n - 1 - drop`.
fn dropping(drop: usize, n: i32) -> (i32, i32) {
    (drop as i32 + 1, n - 1 - drop as i32)
}

/// The caption band of a restored window. A dialog's caption is a row shorter and leaves out the
/// [`DIALOG_CAPTION_DROP`] row.
pub fn caption(s: &Scheme, d: i32) -> PartImage {
    let (top, bottom) = dropping(DIALOG_CAPTION_DROP, CAPTION_HEIGHT);
    band([&s.caption.normal, &s.caption.inactive], CAPTION_HEIGHT, Some(CAPTION_RADIUS), d)
        .sizing_at_height(
            DIALOG_CAPTION_HEIGHT,
            Insets::new(CAPTION_LEFT, top, CAPTION_RIGHT, bottom),
        )
}

/// Square to the screen's edges: the band's rows and shaded ends, no rim.
pub fn max_caption(s: &Scheme, d: i32) -> PartImage {
    band([&s.max_caption.normal, &s.max_caption.inactive], MAX_CAPTION_HEIGHT, None, d)
}

fn side_column(f: &Face, col: i32, n: i32, inward: bool) -> Px {
    let i = if inward { col } else { n - 1 - col };
    Stops(&stops(f.across)).at((f64::from(i) + 0.5) / f64::from(n))
}

/// A dialog's 3 px border leaves out column `drop`.
fn side(faces: [&Face; 2], n: i32, inward: bool, drop: usize, d: i32) -> PartImage {
    let frames = faces.map(|f| {
        shape::draw(n, SIDE_ROWS, d, |x, _| {
            let c = (x as i32) / d;
            side_column(f, if inward { c } else { n - 1 - c }, n, inward)
        })
    });
    let (left, right) = dropping(drop, n);
    PartImage::new(Canvas::stacked(&frames), &[State::Normal, State::Inactive], d)
        .sizing(Insets::new(left, 0, right, 0))
        .fill(Fill::StretchCentred)
}

pub fn frame_left(s: &Scheme, d: i32) -> PartImage {
    let f = &s.frame_left;
    side([&f.normal, &f.inactive], FRAME, true, s.metrics.dialog_drop.left, d)
}

pub fn frame_right(s: &Scheme, d: i32) -> PartImage {
    let f = &s.frame_right;
    side([&f.normal, &f.inactive], FRAME, false, s.metrics.dialog_drop.right, d)
}

/// The side borders' columns turn into the bottom rows, mitred on the diagonal from the outer
/// corner. A dialog's border leaves out its [`DIALOG_BOTTOM_DROP`] row, corners and all.
pub fn frame_bottom(s: &Scheme, d: i32) -> PartImage {
    let (n, corner) = (FRAME, BOTTOM_CORNER);
    let w = corner + BOTTOM_MIDDLE + corner;
    let states = [
        (&s.frame_bottom.normal, &s.frame_left.normal, &s.frame_right.normal),
        (&s.frame_bottom.inactive, &s.frame_left.inactive, &s.frame_right.inactive),
    ];
    let frames = states.map(|(bottom, left, right)| {
        let rows = stops(bottom.down);
        shape::draw(w, n, d, |x, y| {
            let k = f64::from(d);
            let (cx, cy) = ((x + 0.5) / k, (y + 0.5) / k);
            let to_bottom = f64::from(n) - cy;
            let row = (y as i32) / d;
            let flat = Stops(&rows).at((f64::from(row) + 0.5) / f64::from(n));
            let (to_side, face, inward) = if cx < f64::from(w) / 2.0 {
                (cx, left, true)
            } else {
                (f64::from(w) - cx, right, false)
            };
            if to_side < to_bottom && to_side < f64::from(n) {
                side_column(face, to_side as i32, n, inward)
            } else {
                flat
            }
        })
    });
    let (top, bottom) = dropping(DIALOG_BOTTOM_DROP, n);
    PartImage::new(Canvas::stacked(&frames), &[State::Normal, State::Inactive], d)
        .sizing(Insets::new(corner, top, corner, bottom))
        .fill(Fill::StretchCentred)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blue::Variant;
    use crate::raster::Rect;

    type Painter = fn(&Scheme, i32) -> PartImage;

    const PARTS: [(&str, Painter); 5] = [
        ("caption", caption),
        ("max_caption", max_caption),
        ("frame_left", frame_left),
        ("frame_right", frame_right),
        ("frame_bottom", frame_bottom),
    ];

    use crate::pins::fnv;

    fn frame_of(img: &PartImage, state: State) -> Canvas {
        let f = img.frame(state);
        let mut c = Canvas::new(f.width as u32, f.height as u32);
        for y in 0..f.height {
            for x in 0..f.width {
                c.put_raw(x, y, img.atlas.get(f.x + x, f.y + y));
            }
        }
        c
    }

    #[test]
    fn frame_parts_pin_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in crate::blue::Tone::ALL {
            for d in [1, 2] {
                for (name, paint) in PARTS {
                    got.push((format!("{v:?} {name} {d}"), fnv(&paint(v.scheme(), d).atlas)));
                }
            }
        }
        crate::pins::check("blue/frame", &got);
    }

    #[test]
    fn the_band_middle_is_flat_so_any_width_stretches_it() {
        use crate::look::styled::fixture::one_part_style;
        use crate::style::Part;
        for v in Variant::ALL {
            let s = v.scheme();
            for (part, img, h) in [
                (Part::Caption, caption(s, 1), CAPTION_HEIGHT),
                (Part::MaxCaption, max_caption(s, 1), MAX_CAPTION_HEIGHT),
            ] {
                let st = one_part_style(part, img);
                for w in [120, 400] {
                    let mut c = Canvas::new(w as u32, h as u32);
                    st.draw(&mut c, Rect::new(0, 0, w, h), part, State::Normal, 1);
                    for y in 0..h {
                        let mid = c.get(CAPTION_LEFT, y);
                        for x in CAPTION_LEFT..w - CAPTION_RIGHT {
                            assert_eq!(c.get(x, y), mid, "{v:?} {part:?} {w} px ({x}, {y})");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn borders_are_whole_columns_and_rows_mitred_at_the_corners() {
        for v in Variant::ALL {
            let s = v.scheme();
            let n = FRAME;
            for paint in [frame_left as Painter, frame_right] {
                let c = frame_of(&paint(s, 2), State::Normal);
                for x in 0..n {
                    assert_eq!(c.get(2 * x, 0), c.get(2 * x + 1, 5), "{v:?} column {x}");
                }
            }
            let left = frame_of(&frame_left(s, 1), State::Normal);
            let right = frame_of(&frame_right(s, 1), State::Normal);
            let b = frame_of(&frame_bottom(s, 1), State::Normal);
            let w = b.width as i32;
            let mid = w / 2;
            assert_eq!(b.get(0, 0), left.get(0, 0), "{v:?} left outer column");
            assert_eq!(b.get(w - 1, 0), right.get(n - 1, 0), "{v:?} right outer column");
            assert_eq!(b.get(0, n - 1), b.get(mid, n - 1), "{v:?} left outer row");
            assert_eq!(b.get(w - 1, n - 1), b.get(mid, n - 1), "{v:?} right outer row");
        }
    }
}
