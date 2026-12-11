//! The `[fonts] contrast` curve on smoothed text. Coverage `c` reads as `255 * (c / 255) ^ g`, with
//! `g` from the ink's BT.709 luma in four buckets: the darkest takes the level's exponent, the next
//! two 2/3 and 1/3 of its step from 1, and the lightest draws coverage as it is. Dark ink comes out
//! heavier; light ink keeps its weight.

use crate::raster::{Canvas, Rect};
use crate::theme::Color;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

/// How much heavier smoothed text in dark ink draws: the `[fonts] contrast` setting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Contrast {
    #[default]
    Off,
    Mild,
    Strong,
}

impl Contrast {
    const ALL: [Contrast; 3] = [Contrast::Off, Contrast::Mild, Contrast::Strong];

    /// The darkest bucket's exponent.
    fn dark(self) -> f32 {
        match self {
            Contrast::Off => 1.0,
            Contrast::Mild => 0.80,
            Contrast::Strong => 0.62,
        }
    }
}

/// Each luma bucket's share of the darkest bucket's step from 1, darkest first.
const BUCKET_WEIGHT: [f32; 4] = [1.0, 2.0 / 3.0, 1.0 / 3.0, 0.0];

type Tables = [[u8; 256]; 4];

static LEVEL: AtomicU8 = AtomicU8::new(0);

/// Sets the contrast smoothed text draws in where its renderer has none of its own
/// ([`super::TextRenderer::with_contrast`]): `level`, or off while `antialias` (`[fonts]
/// antialias`) is off. Hosts call it as the config loads and changes, then redraw.
pub fn set_contrast(level: Contrast, antialias: bool) {
    let level = if antialias { level } else { Contrast::Off };
    LEVEL.store(level as u8, Ordering::Relaxed);
}

/// The contrast [`set_contrast`] last set.
pub fn current_contrast() -> Contrast {
    Contrast::ALL[usize::from(LEVEL.load(Ordering::Relaxed)).min(2)]
}

fn tables(level: Contrast) -> &'static Tables {
    static T: [OnceLock<Tables>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    T[level as usize].get_or_init(|| {
        let mut t = [[0u8; 256]; 4];
        for (table, w) in t.iter_mut().zip(BUCKET_WEIGHT) {
            let g = 1.0 - w * (1.0 - level.dark());
            for (i, v) in table.iter_mut().enumerate() {
                *v = (255.0 * (i as f32 / 255.0).powf(g)).round() as u8;
            }
        }
        t
    })
}

/// The coverage map smoothed text in `ink` reads through at `level`; `None` at [`Contrast::Off`]
/// and for the lightest inks, which draw coverage as it is.
pub(crate) fn curve(level: Contrast, ink: Color) -> Option<&'static [u8; 256]> {
    if level == Contrast::Off {
        return None;
    }
    let luma = 0.2126 * f32::from(ink.r) + 0.7152 * f32::from(ink.g) + 0.0722 * f32::from(ink.b);
    let bucket = ((luma / 64.0) as usize).min(3);
    (BUCKET_WEIGHT[bucket] > 0.0).then(|| &tables(level)[bucket])
}

/// Inks `mask`, a run of smoothed text drawn on a clear scratch, in `ink` at `level`:
/// [`Canvas::blit_mask`] with coverage read through [`curve`]. One mask per run, so glyphs that
/// overlap take the curve once.
#[expect(clippy::too_many_arguments)]
pub(crate) fn ink_mask(
    canvas: &mut Canvas,
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    mask: &[u8],
    ink: Color,
    level: Contrast,
    clip: Rect,
) {
    match curve(level, ink) {
        Some(map) => canvas.blit_mask_mapped(x, y, w, h, mask, ink, map, clip),
        None => canvas.blit_mask(x, y, w, h, mask, ink, true, clip),
    }
}

/// Asserts that `draw`, painting text in an ink at a level over an opaque ground, inks black
/// heavier at Strong than at Off and white the same at both.
#[cfg(test)]
pub(crate) fn assert_follows_contrast(what: &str, draw: impl Fn(Contrast, Color) -> Vec<u32>) {
    let green = |px: Vec<u32>| -> u64 { px.iter().map(|&p| u64::from((p >> 8) & 0xFF)).sum() };
    let (black, white) = (Color::rgb(0, 0, 0), Color::rgb(0xFF, 0xFF, 0xFF));
    let off = green(draw(Contrast::Off, black));
    let strong = green(draw(Contrast::Strong, black));
    assert!(
        strong < off,
        "{what}: black at strong ({strong}) is darker than at off ({off})"
    );
    assert!(
        draw(Contrast::Off, white) == draw(Contrast::Strong, white),
        "{what}: white draws the same at strong as at off"
    );
}
