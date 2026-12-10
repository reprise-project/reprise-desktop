//! Subpixel coverage for smoothed outline glyphs. The outline is rendered three times as wide
//! through a face transform, which FreeType applies after hinting, so the plane is hinted exactly
//! as its grey glyph. Each row then runs through a five-tap filter and folds into red, green and
//! blue triples that start on a whole pixel of the pen. Layout never reads these planes: a
//! glyph's place, advance and ink come from its grey glyph, and text that cannot draw per
//! subpixel draws that glyph.

use super::{Face, SHEAR_RISE, coverage};
use freetype::face::LoadFlag;
use freetype::freetype_sys::{FT_GLYPH_FORMAT_OUTLINE, FT_Matrix, FT_Vector};

/// The coverage map [`crate::raster::Canvas::blit_mask_lcd`] reads coverage through when text
/// takes it as drawn.
pub(super) const LINEAR: [u8; 256] = {
    let mut t = [0; 256];
    let mut i = 0;
    while i < 256 {
        t[i] = i as u8;
        i += 1;
    }
    t
};

/// Weights over five subpixels, summing to 256: each subpixel's ink spreads to its neighbours so
/// a stem's colour fringes stay faint.
const FIR: [u32; 5] = [0x08, 0x4D, 0x56, 0x4D, 0x08];

/// The outline a smoothed grey glyph was rendered from: its face, glyph index and load px.
#[derive(Clone)]
pub(super) struct Source {
    pub(super) face: Face,
    pub(super) index: u32,
    pub(super) px: u32,
}

/// A glyph's subpixel coverage: `width * height` pixels of red, green and blue coverage, placed
/// like [`super::Glyph`]'s bitmap.
pub(super) struct LcdGlyph {
    pub(super) plane: Vec<u8>,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) left: i32,
    pub(super) top: i32,
}

/// The face's transform set three times as wide while it lives, back to none when dropped.
struct Widened<'f>(&'f Face);

impl<'f> Widened<'f> {
    fn new(face: &'f Face) -> Widened<'f> {
        set_transform(face, 3);
        Widened(face)
    }
}

impl Drop for Widened<'_> {
    fn drop(&mut self) {
        set_transform(self.0, 1);
    }
}

fn set_transform(face: &Face, x: i64) {
    let mut m = FT_Matrix {
        xx: (x << 16) as _,
        xy: 0,
        yx: 0,
        yy: 1 << 16,
    };
    let mut delta = FT_Vector { x: 0, y: 0 };
    face.set_transform(&mut m, &mut delta);
}

/// `src`'s glyph as subpixel coverage, sheared as [`super::Glyph::sheared`] when `sheared`;
/// `None` when it loads as anything but an outline.
pub(super) fn rasterize_lcd(src: &Source, sheared: bool) -> Option<LcdGlyph> {
    let face = &src.face;
    face.set_pixel_sizes(0, src.px).ok()?;
    let slot = {
        let _wide = Widened::new(face);
        let flags = LoadFlag::TARGET_NORMAL | LoadFlag::NO_BITMAP;
        face.load_glyph(src.index, flags).ok()?;
        let slot = face.glyph();
        if slot.raw().format != FT_GLYPH_FORMAT_OUTLINE {
            return None;
        }
        slot.render_glyph(freetype::RenderMode::Normal).ok()?;
        slot
    };
    let bm = slot.bitmap();
    let (w3, h) = (bm.width() as usize, bm.rows() as usize);
    let glyph = fold(&coverage(&bm), w3, h, slot.bitmap_left(), slot.bitmap_top());
    Some(if sheared { glyph.sheared() } else { glyph })
}

/// `ink`, `w3` subpixels by `h` rows whose first subpixel sits `left3` subpixels from the pen,
/// filtered and folded into pixels.
fn fold(ink: &[u8], w3: usize, h: usize, left3: i32, top: i32) -> LcdGlyph {
    if w3 == 0 || h == 0 {
        return LcdGlyph {
            plane: Vec::new(),
            width: 0,
            height: 0,
            left: 0,
            top,
        };
    }
    // The filter spreads two subpixels past each side.
    let start = left3 - 2;
    let left = start.div_euclid(3);
    let lead = (start - left * 3) as usize;
    let width = (lead + w3 + 4).div_ceil(3);
    let mut plane = vec![0; width * 3 * h];
    for (row, out) in ink.chunks_exact(w3).zip(plane.chunks_exact_mut(width * 3)) {
        for j in 0..w3 + 4 {
            let sum: u32 = (FIR.iter().enumerate())
                .filter_map(|(k, wk)| {
                    let i = (j + k).checked_sub(4)?;
                    Some(wk * u32::from(*row.get(i)?))
                })
                .sum();
            out[lead + j] = ((sum + 128) >> 8).min(255) as u8;
        }
    }
    LcdGlyph {
        plane,
        width,
        height: h,
        left,
        top,
    }
}

impl LcdGlyph {
    fn sheared(self) -> LcdGlyph {
        if self.width == 0 {
            return self;
        }
        let (plane, width, lo) = shear(&self.plane, self.width * 3, self.height, self.top, 3);
        LcdGlyph {
            plane,
            width: width / 3,
            left: self.left + lo,
            ..self
        }
    }
}

/// Rows of `ink`, `stride` bytes each, moved right a pixel of `bpp` bytes for each
/// [`SHEAR_RISE`] rows over the baseline (`top` rows above the first) and left under it: the
/// new rows, their stride and the leftmost shift.
pub(super) fn shear(
    ink: &[u8],
    stride: usize,
    height: usize,
    top: i32,
    bpp: usize,
) -> (Vec<u8>, usize, i32) {
    let shift = |row: usize| (top - 1 - row as i32).div_euclid(SHEAR_RISE);
    let lo = shift(height - 1);
    let width = stride + (shift(0) - lo) as usize * bpp;
    let mut out = vec![0; width * height];
    for (row, line) in ink.chunks(stride).enumerate() {
        let x = row * width + (shift(row) - lo) as usize * bpp;
        out[x..x + stride].copy_from_slice(line);
    }
    (out, width, lo)
}
