//! Dark Glass: the control art's light faces turned dark. Each pixel's OKLab
//! lightness goes through a curve with hue and chroma kept, so gloss order is
//! preserved, outlines stay lighter than their faces, ink turns light, hot and
//! pressed faces go dark blue, and saturated outlines and glows keep their
//! colour. Translucent dark pixels are shadows and stay as they are.

use std::collections::HashMap;

use crate::glass::Mode;
use crate::oklab::{curve, lab as oklab, premultiply, smoothstep, srgb, unpremultiply};
use crate::style::PartImage;
use crate::theme::Color;

/// Lightness map for grey pixels, linear between points. Ink (0) goes
/// near-white, outlines (up to 0.72) stay lighter than faces, and a face's
/// range (0.80..1) lands on 0.19..0.33 in order, so no gradient turns back.
const CURVE: [(f32, f32); 7] = [
    (0.00, 0.93),
    (0.40, 0.72),
    (0.62, 0.58),
    (0.72, 0.50),
    (0.80, 0.19),
    (0.90, 0.23),
    (1.00, 0.33),
];

/// The same for tinted pixels: hot and pressed faces start at 0.72 and go
/// dark in order. Tinted outlines (up to 0.64) and ink turn light as grey ones do.
const TINTED_CURVE: [(f32, f32); 7] = [
    (0.00, 0.93),
    (0.40, 0.72),
    (0.64, 0.58),
    (0.72, 0.15),
    (0.80, 0.19),
    (0.90, 0.23),
    (1.00, 0.33),
];

/// OKLab chroma range over which a pixel moves from [`CURVE`] to [`TINTED_CURVE`].
const TINTED: (f32, f32) = (0.015, 0.04);

/// OKLab chroma range from which a pixel keeps its lightness (saturated outline, glow, fill).
const CHROMA_KEPT: (f32, f32) = (0.10, 0.14);

/// Lightness range from which a saturated pixel keeps its lightness: saturated
/// ink, such as a check mark's navy, turns light like grey ink.
const KEPT_ABOVE: (f32, f32) = (0.40, 0.50);

const SHADOW_ALPHA: u32 = 0xF0;
/// Translucent pixels darker than this are shadows, which a recolouring keeps as they are.
pub(super) const SHADOW_LIGHTNESS: f32 = 0.5;

pub fn remap_px(px: u32) -> u32 {
    let a = px >> 24;
    if a == 0 {
        return px;
    }
    let lab = oklab(unpremultiply(px));
    if a < SHADOW_ALPHA && lab[0] < SHADOW_LIGHTNESS {
        return px;
    }
    let chroma = lab[1].hypot(lab[2]);
    let tint = smoothstep(TINTED.0, TINTED.1, chroma);
    let dark = curve(&CURVE, lab[0]) * (1.0 - tint) + curve(&TINTED_CURVE, lab[0]) * tint;
    let keep = smoothstep(CHROMA_KEPT.0, CHROMA_KEPT.1, chroma)
        * smoothstep(KEPT_ABOVE.0, KEPT_ABOVE.1, lab[0]);
    let l = dark * (1.0 - keep) + lab[0] * keep;
    premultiply(srgb([l, lab[1], lab[2]]), a)
}

pub fn remap_color(c: Color) -> Color {
    let px = remap_px(0xFF00_0000 | u32::from(c.r) << 16 | u32::from(c.g) << 8 | u32::from(c.b));
    Color::rgb((px >> 16) as u8, (px >> 8) as u8, px as u8)
}

/// The art repeats its colours, so each is worked out once.
pub fn remap_part(mut img: PartImage) -> PartImage {
    let mut seen: HashMap<u32, u32> = HashMap::new();
    for p in &mut img.atlas.pixels {
        *p = *seen.entry(*p).or_insert_with(|| remap_px(*p));
    }
    img
}

impl Mode {
    /// In the dark mode a light ink turns through the remap.
    pub(super) fn ink(self, light: Color) -> Color {
        match self {
            Mode::Light => light,
            Mode::Dark => remap_color(light),
        }
    }

    /// [`Mode::ink`] for a drawn part.
    pub(super) fn art(self, light: PartImage) -> PartImage {
        match self {
            Mode::Light => light,
            Mode::Dark => remap_part(light),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lightness(c: Color) -> f32 {
        oklab(rgb(c))[0]
    }

    fn rgb(c: Color) -> [f32; 3] {
        [c.r, c.g, c.b].map(|v| f32::from(v) / 255.0)
    }

    #[test]
    fn oklab_round_trips_srgb() {
        for c in [0x000000, 0xFFFFFF, 0x3399FF, 0xF0F0F0, 0x707070, 0xC42B1C] {
            let px = 0xFF00_0000 | c;
            let back = srgb(oklab(unpremultiply(px)));
            let again = premultiply(back, 255);
            assert_eq!(again, px, "{c:06X} survives OKLab and back");
        }
    }

    #[test]
    fn white_and_the_face_go_dark_in_order() {
        let white = remap_color(Color::rgb(0xFF, 0xFF, 0xFF));
        let face = remap_color(Color::rgb(0xF0, 0xF0, 0xF0));
        let low = remap_color(Color::rgb(0xDC, 0xDC, 0xDC));
        assert!(lightness(white) < 0.35, "white turns dark, got {white:?}");
        assert!(
            lightness(low) < lightness(face) && lightness(face) < lightness(white),
            "a face's gloss keeps its order: {low:?} < {face:?} < {white:?}"
        );
    }

    #[test]
    fn outlines_stay_lighter_than_the_faces_and_ink_turns_light() {
        let face = remap_color(Color::rgb(0xF0, 0xF0, 0xF0));
        let outline = remap_color(Color::rgb(0x70, 0x70, 0x70));
        let ink = remap_color(Color::rgb(0x00, 0x00, 0x00));
        assert!(
            lightness(outline) > lightness(face) + 0.1,
            "707070 outline {outline:?} stands out of {face:?}"
        );
        assert!(ink.r > 0xD0 && ink.g > 0xD0 && ink.b > 0xD0, "black ink turns light, got {ink:?}");
    }

    #[test]
    fn saturated_pixels_and_hues_keep() {
        let blue = Color::rgb(0x33, 0x99, 0xFF);
        let kept = remap_color(blue);
        for (a, b) in [(kept.r, blue.r), (kept.g, blue.g), (kept.b, blue.b)] {
            assert!(a.abs_diff(b) <= 1, "3399FF keeps, got {kept:?}");
        }
        let pale = remap_color(Color::rgb(0xE5, 0xF1, 0xFB));
        assert!(pale.b > pale.r, "a pale blue face stays blue when dark, got {pale:?}");
    }

    #[test]
    fn a_pale_blue_face_goes_dark_in_order_and_navy_ink_turns_light() {
        let top = remap_color(Color::rgb(0xE5, 0xF4, 0xFC));
        let band = remap_color(Color::rgb(0x72, 0xB9, 0xDF));
        assert!(
            lightness(band) < lightness(top) && lightness(top) < 0.35,
            "a pressed face's deeper band {band:?} stays under its pale top {top:?}, both dark"
        );
        let navy = remap_color(Color::rgb(0x04, 0x22, 0x71));
        assert!(
            lightness(navy) > 0.7 && navy.b > navy.r,
            "a navy check mark turns light blue, got {navy:?}"
        );
    }

    #[test]
    fn a_face_gradient_never_turns_back() {
        let mut last = 0.0;
        for v in 0xCC..=0xFF {
            let l = lightness(remap_color(Color::rgb(v, v, v)));
            assert!(l >= last, "{v:02X} goes dark in order, got {l}");
            last = l;
        }
    }

    #[test]
    fn alpha_is_untouched_and_shadows_and_clear_pixels_keep() {
        assert_eq!(remap_px(0), 0, "a clear pixel stays clear");
        let shadow = 0x4000_0000;
        assert_eq!(remap_px(shadow), shadow, "a translucent black shadow stays dark");
        let half_white = 0x8080_8080;
        assert_eq!(remap_px(half_white) >> 24, 0x80, "alpha is kept");
    }
}
