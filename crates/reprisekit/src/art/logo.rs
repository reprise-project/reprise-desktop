//! The Reprise mark: an R drawn as one ribbon. Each size is its own drawing on its own pixel grid
//! (`logo/r16.png` and up), written by `scripts/logo/build.py`; edit the script, not the masks.

use std::sync::{Mutex, OnceLock};

use crate::raster::{Canvas, Rect};
use crate::shape::segment_distance;
use crate::theme::Color;

const SIZES: [usize; 4] = [16, 24, 32, 48];
const PNGS: [&[u8]; 4] = [
    include_bytes!("logo/r16.png"),
    include_bytes!("logo/r24.png"),
    include_bytes!("logo/r32.png"),
    include_bytes!("logo/r48.png"),
];

fn drawn(i: usize) -> &'static [u8] {
    static MASKS: [OnceLock<Vec<u8>>; 4] = [const { OnceLock::new() }; 4];
    MASKS[i].get_or_init(|| {
        let size = SIZES[i];
        let mut decoder = png::Decoder::new(std::io::Cursor::new(PNGS[i]));
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().expect("logo mask: png header");
        let mut buf = vec![0u8; reader.output_buffer_size().expect("logo mask: size")];
        let info = reader.next_frame(&mut buf).expect("logo mask: png data");
        assert_eq!(
            (info.color_type, info.bit_depth, info.width as usize, info.height as usize),
            (png::ColorType::Grayscale, png::BitDepth::Eight, size, size),
            "logo mask r{size}.png is not {size}x{size} 8-bit grey",
        );
        buf.truncate(size * size);
        buf
    })
}

pub fn coverage(px: usize) -> Vec<u8> {
    let (src, n) = match SIZES.iter().rposition(|&s| px.is_multiple_of(s)) {
        Some(i) => (drawn(i), SIZES[i]),
        None => (drawn(SIZES.len() - 1), SIZES[SIZES.len() - 1]),
    };
    (0..px * px).map(|i| src[(i / px) * n / px * n + (i % px) * n / px]).collect()
}

pub fn draw(c: &mut Canvas, x: i32, y: i32, px: i32, color: Color) {
    let s = c.scale();
    let dev = (px * s).max(0) as usize;
    let mask = coverage(dev);
    let clip = c.bounds();
    c.blit_mask(x * s, y * s, dev, dev, &mask, color, true, clip);
}

/// The mask laid out for exactly `px` when there is one, else the ribbon at `px`: a size between
/// the drawn ones stays smooth instead of sampling a larger mask.
pub fn coverage_any(px: usize) -> Vec<u8> {
    if SIZES.contains(&px) { coverage(px) } else { path_coverage(px) }
}

/// [`draw`] through [`coverage_any`].
pub fn draw_any(c: &mut Canvas, x: i32, y: i32, px: i32, color: Color) {
    if !c.reaches(Rect::new(x, y, px, px)) {
        return;
    }
    let s = c.scale();
    let dev = (px * s).max(0) as usize;
    let mask = coverage_any(dev);
    let clip = c.bounds();
    c.blit_mask(x * s, y * s, dev, dev, &mask, color, true, clip);
}

struct Ribbon {
    size: f64,
    w: f64,
    gap: f64,
    /// The stem's x and the bar's y; the foot and the leg end as far from the other sides.
    edge: f64,
    bowl_x: f64,
}

const RIBBONS: [Ribbon; 4] = [
    Ribbon { size: 24.0, w: 4.0, gap: 1.0, edge: 3.0, bowl_x: 16.5 },
    Ribbon { size: 32.0, w: 5.0, gap: 1.5, edge: 4.5, bowl_x: 21.5 },
    Ribbon { size: 48.0, w: 8.0, gap: 1.5, edge: 6.0, bowl_x: 33.0 },
    Ribbon { size: 64.0, w: 10.0, gap: 1.8, edge: 9.0, bowl_x: 41.0 },
];

impl Ribbon {
    fn inks(&self, p: (f64, f64)) -> bool {
        let h = self.w / 2.0;
        let (edge, end) = (self.edge, self.size - self.edge);
        let (bowl_r, fold) = (0.1875 * self.size, 0.375 * self.size);
        let cy = edge + bowl_r;
        let low = cy + bowl_r;
        let leg = segment_distance(p, (fold, low), (end, end));
        if leg <= h {
            return true;
        }
        if leg < h + self.gap {
            return false;
        }
        let bowl = if p.0 >= self.bowl_x {
            ((p.0 - self.bowl_x).hypot(p.1 - cy) - bowl_r).abs()
        } else {
            f64::INFINITY
        };
        let stem = segment_distance(p, (edge, end), (edge, edge));
        let bar = segment_distance(p, (edge, edge), (self.bowl_x, edge));
        let foot = segment_distance(p, (self.bowl_x, low), (fold, low));
        bowl.min(stem).min(bar).min(foot) <= h
    }
}

/// The ribbon's coverage at `px`, painted once per size and kept: the orb draws it on every bar
/// redraw.
pub fn path_coverage(px: usize) -> Vec<u8> {
    static KEPT: Mutex<Vec<(usize, Vec<u8>)>> = Mutex::new(Vec::new());
    let mut kept = reprisexdg::mutex::lock(&KEPT);
    if let Some((_, m)) = kept.iter().find(|(n, _)| *n == px) {
        return m.clone();
    }
    if kept.len() >= PATHS_KEPT {
        kept.remove(0);
    }
    let m = paint_path(px);
    kept.push((px, m.clone()));
    m
}

const PATHS_KEPT: usize = 8;

fn paint_path(px: usize) -> Vec<u8> {
    let r = RIBBONS.iter().find(|r| r.size == px as f64).unwrap_or(if px < 24 {
        &RIBBONS[0]
    } else {
        &RIBBONS[3]
    });
    let k = r.size / px as f64;
    const N: usize = 8;
    (0..px * px)
        .map(|i| {
            let (x, y) = ((i % px) as f64, (i / px) as f64);
            let mut n = 0;
            for sy in 0..N {
                for sx in 0..N {
                    let p = (
                        (x + (sx as f64 + 0.5) / N as f64) * k,
                        (y + (sy as f64 + 0.5) / N as f64) * k,
                    );
                    n += usize::from(r.inks(p));
                }
            }
            (n * 255 / (N * N)) as u8
        })
        .collect()
}

pub fn draw_path(c: &mut Canvas, x: i32, y: i32, px: i32, color: Color) {
    let s = c.scale();
    let dev = (px * s).max(0) as usize;
    let mask = path_coverage(dev);
    let clip = c.bounds();
    c.blit_mask(x * s, y * s, dev, dev, &mask, color, true, clip);
}

#[cfg(test)]
pub(crate) fn assert_drawn(c: &Canvas, x: i32, y: i32, px: i32, ink: Color) {
    assert_inked(c, x, y, px, &coverage(px as usize), ink);
}

#[cfg(test)]
pub(crate) fn assert_any_drawn(c: &Canvas, x: i32, y: i32, px: i32, ink: Color) {
    assert_inked(c, x, y, px, &coverage_any(px as usize), ink);
}

#[cfg(test)]
pub(crate) fn assert_path_drawn(c: &Canvas, x: i32, y: i32, px: i32, ink: Color) {
    assert_inked(c, x, y, px, &path_coverage(px as usize), ink);
}

#[cfg(test)]
fn assert_inked(c: &Canvas, x: i32, y: i32, px: i32, m: &[u8], ink: Color) {
    let mut full = 0;
    for (i, &a) in m.iter().enumerate() {
        let (mx, my) = ((i % px as usize) as i32, (i / px as usize) as i32);
        if a == 255 {
            full += 1;
            assert_eq!(
                c.get(x + mx, y + my),
                ink.argb(),
                "the {px} px mark at ({x}, {y}) inks ({mx}, {my})"
            );
        }
    }
    assert!(full > 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows16() -> Vec<String> {
        coverage(16)
            .chunks(16)
            .map(|r| {
                r.iter()
                    .map(|&a| match a {
                        255 => '#',
                        0 => '.',
                        _ => '+',
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn the_16_px_mark_has_a_3_px_stem_and_a_1_px_gap_where_the_leg_folds() {
        let rows = rows16();
        for row in &rows[2..14] {
            assert_eq!(&row[1..4], "###", "{row}");
        }
        assert_eq!(rows[7], ".###..+#.#####+.");
        assert_eq!(rows[8], ".###.+###.####+.");
        assert_eq!(&rows[9][10..11], ".");
        assert!(rows[0].chars().chain(rows[15].chars()).all(|c| c == '.'));
    }

    #[test]
    fn every_drawn_size_decodes_square_and_inks_its_corners_clear() {
        for &n in &SIZES {
            let m = coverage(n);
            assert_eq!(m.len(), n * n);
            assert_eq!(m[0], 0, "{n}: top-left clear");
            assert_eq!(m[n * n - 1], 0, "{n}: bottom-right clear");
            assert!(m.iter().filter(|&&a| a == 255).count() > n * n / 4, "{n}: solid ink");
        }
    }

    #[test]
    fn the_ribbon_draws_the_same_mark_as_the_masks() {
        for n in [24, 32, 48] {
            let (path, mask) = (path_coverage(n), coverage(n));
            let off: usize =
                path.iter().zip(&mask).map(|(&a, &b)| usize::from(a.abs_diff(b))).sum();
            assert!(off < n * n * 26, "{n}: {off} levels off in all");
            assert!(path.iter().filter(|&&a| a == 255).count() > n * n / 4);
            assert_eq!(path[0], 0, "{n}: top-left clear");
            assert!(path.iter().any(|a| (1..255).contains(a)), "{n}: soft edges");
        }
    }

    #[test]
    fn any_size_takes_its_own_mask_or_else_the_ribbon() {
        for n in SIZES {
            assert_eq!(coverage_any(n), coverage(n), "{n}");
        }
        for n in [30, 36, 37, 64] {
            assert_eq!(coverage_any(n), path_coverage(n), "{n}");
        }
    }

    #[test]
    fn a_multiple_of_a_drawn_size_is_that_drawing_blown_up() {
        let m16 = coverage(16);
        let m64 = coverage(64);
        let m32 = coverage(32);
        for y in 0..64 {
            for x in 0..64 {
                assert_eq!(m64[y * 64 + x], m32[(y / 2) * 32 + x / 2]);
            }
        }
        let m80 = coverage(80);
        assert_eq!(m80[7 * 5 * 80 + 9 * 5], m16[7 * 16 + 9]);
    }

    #[test]
    fn draw_inks_the_mark_in_its_colour_at_the_canvas_scale() {
        let mut c = Canvas::with_scale(20, 20, 2);
        let ink = Color::rgb(0x0a, 0x24, 0x6a);
        draw(&mut c, 2, 2, 16, ink);
        assert_eq!(c.get(4, 10), 0xFF00_0000 | 0x0a246a);
        assert_eq!(c.get(2, 2), 0, "the mark's clear corner");
    }
}
