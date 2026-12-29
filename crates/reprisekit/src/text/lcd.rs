//! Subpixel coverage for smoothed outline glyphs. The outline renders three times as wide through a
//! face transform, which FreeType applies after hinting, so the plane is hinted as its grey glyph.
//! Layout never reads these planes: a glyph's place, advance and ink come from its grey glyph,
//! which also draws where the plane cannot.

use super::{Face, SHEAR_RISE, coverage};
use freetype::face::LoadFlag;
use freetype::freetype_sys::{FT_GLYPH_FORMAT_OUTLINE, FT_Matrix, FT_Vector};

/// Summing to 256: each subpixel's ink spreads to its neighbours, so a stem's colour fringes stay
/// faint.
const FIR: [u32; 5] = [0x08, 0x4D, 0x56, 0x4D, 0x08];

/// What a smoothed grey glyph was rendered from.
#[derive(Clone)]
pub(super) struct Source {
    pub(super) face: Face,
    pub(super) index: u32,
    pub(super) px: u32,
    /// Pixels its ink reaches further right ([`super::Glyph::thicker`]).
    pub(super) thicker: usize,
}

/// `width * height` pixels of red, green and blue coverage, placed like [`super::Glyph`]'s bitmap.
pub(super) struct LcdGlyph {
    pub(super) plane: Vec<u8>,
    pub(super) width: usize,
    pub(super) height: usize,
    pub(super) left: i32,
    pub(super) top: i32,
}

/// Sets the face's transform three times as wide while it lives.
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
    let mut m = FT_Matrix { xx: (x << 16) as _, xy: 0, yx: 0, yy: 1 << 16 };
    let mut delta = FT_Vector { x: 0, y: 0 };
    face.set_transform(&mut m, &mut delta);
}

/// `None` when the glyph loads as anything but an outline.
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
    let (ink, by3) = (coverage(&bm), 3 * src.thicker);
    let (left3, top) = (slot.bitmap_left(), slot.bitmap_top());
    let glyph = match w3 {
        0 => fold(&ink, w3, h, left3, top),
        _ => fold(&thicken(&ink, w3, by3), w3 + by3, h, left3, top),
    };
    Some(if sheared { glyph.sheared() } else { glyph })
}

/// `ink` is `w3` subpixels by `h` rows, the first one `left3` subpixels from the pen.
fn fold(ink: &[u8], w3: usize, h: usize, left3: i32, top: i32) -> LcdGlyph {
    if w3 == 0 || h == 0 {
        return LcdGlyph { plane: Vec::new(), width: 0, height: 0, left: 0, top };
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
    LcdGlyph { plane, width, height: h, left, top }
}

impl LcdGlyph {
    fn sheared(self) -> LcdGlyph {
        if self.width == 0 {
            return self;
        }
        let (plane, width, lo) = shear(&self.plane, self.width * 3, self.height, self.top, 3);
        LcdGlyph { plane, width: width / 3, left: self.left + lo, ..self }
    }
}

/// The rows of `ink`, `stride` pixels each, with every pixel's ink reaching `by` pixels right.
pub(super) fn thicken(ink: &[u8], stride: usize, by: usize) -> Vec<u8> {
    let reach = |row: &[u8], x: usize| {
        let from = x.saturating_sub(by);
        row[from.min(stride)..(x + 1).min(stride)].iter().copied().max().unwrap_or(0)
    };
    let rows = ink.chunks_exact(stride);
    rows.flat_map(|row| (0..stride + by).map(move |x| reach(row, x))).collect()
}

/// Moves the rows of `ink`, `stride` bytes each, right a `bpp`-byte pixel per [`SHEAR_RISE`] rows
/// over the baseline and left under it; returns the new rows, their stride and the leftmost shift.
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
