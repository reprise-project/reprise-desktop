//! Molten's lens: near a shape's outer edge the glass reads the backdrop from farther out along the
//! edge's normal, so what lies just past the edge bends into it, and the edge catches the light.
//!
//! The band widens with the shape, up to [`BAND`], and never passes half its thinner side, so the
//! bend is gone before the shape's middle where the normal turns. An edge on or past the output's
//! border has nothing beyond it to bend and gets neither bend nor light: the shader's lens box is
//! the shape pushed out past such edges.
//!
//! The glass shader draws both. Lengths are logical pixels, scaled to the output.

use reprisekit::glass::Material;
use smithay::utils::{Physical, Rectangle, Size};

/// The widest band, in logical pixels: a window's whole caption and the
/// taskbar's top half bend; a window's 8 px sides bend all across.
pub const BAND: f32 = 32.0;

/// How far out the edge reads, as a share of the band.
pub const BEND: f32 = 1.25;

/// Red bends this much farther than green, blue this much less. Above about 0.15 it reads as a
/// broken lens.
pub const DISPERSION: f32 = 0.06;

/// Pushes the backdrop's colours away from their grey; 1.0 is off.
pub const VIBRANCE: f32 = 1.4;

/// Degrees left of straight up.
pub const LIGHT_ANGLE: f32 = 35.0;

pub const SPEC_POWER: f32 = 2.0;

/// Of the highlight, on an edge square to the light.
pub const SPEC_FLOOR: f32 = 0.2;

/// Of the highlight, on an edge facing away from the light.
pub const SPEC_BACK: f32 = 0.7;

pub const SPEC_TINT: f32 = 0.35;

pub const RIM: f32 = 0.8;

pub const RIM_FADE: f32 = 1.0;

pub const GLOW: f32 = 10.0;

pub const GLOW_SHARE: f32 = 0.3;

/// Of a dark band [`SHADE_AT`] in, so the edge reads as rounded glass; 0 is off.
pub const SHADE: f32 = 0.12;

pub const SHADE_AT: f32 = 4.0;

pub const SHADE_WIDTH: f32 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lens {
    pub band: f32,
    pub strength: f32,
    pub rim: f32,
    pub scale: f32,
    /// The box whose edges bend, shape-local physical pixels: the shape,
    /// pushed past every edge on or beyond the output's border.
    pub area: [f32; 4],
}

impl Lens {
    /// `shape` is in output-local physical pixels. None for the materials that do not bend.
    pub fn new(
        material: Material,
        shape: Rectangle<i32, Physical>,
        output: Size<i32, Physical>,
        scale: f64,
    ) -> Option<Lens> {
        if material != Material::Molten {
            return None;
        }
        let band = band(shape.size, scale);
        if band <= 0.0 {
            return None;
        }
        let strength = BEND * band;
        // Far enough that the pushed edge's band never reaches the shape.
        let away = band + strength;
        let (w, h) = (shape.size.w as f32, shape.size.h as f32);
        let (mut x0, mut y0, mut x1, mut y1) = (0.0, 0.0, w, h);
        if shape.loc.x <= 0 {
            x0 -= away;
        }
        if shape.loc.y <= 0 {
            y0 -= away;
        }
        if shape.loc.x + shape.size.w >= output.w {
            x1 += away;
        }
        if shape.loc.y + shape.size.h >= output.h {
            y1 += away;
        }
        Some(Lens {
            band,
            strength,
            rim: RIM,
            scale: scale as f32,
            area: [x0, y0, x1 - x0, y1 - y0],
        })
    }

    /// How far past the shape the lookup can read (red bends farthest):
    /// the element's geometry grows by this on top of the blur's reach.
    pub fn reach(&self) -> i32 {
        (self.strength * (1.0 + DISPERSION)).ceil() as i32
    }
}

pub fn band(size: Size<i32, Physical>, scale: f64) -> f32 {
    let half = size.w.min(size.h) as f32 / 2.0;
    (BAND * scale as f32).min(half).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, Physical> {
        Rectangle::new((x, y).into(), (w, h).into())
    }

    const OUT: (i32, i32) = (1920, 1080);

    #[test]
    fn the_band_widens_with_the_shape_up_to_its_cap() {
        let s = |w, h| Size::from((w, h));
        assert_eq!(band(s(800, 600), 1.0), BAND, "a window: the full band");
        assert_eq!(band(s(1920, 40), 1.0), 20.0, "a 40 px taskbar: half");
        assert_eq!(band(s(1920, 30), 1.0), 15.0);
        assert_eq!(band(s(800, 600), 2.0), 2.0 * BAND, "scaled");
        assert_eq!(band(s(0, 40), 1.0), 0.0);
    }

    #[test]
    fn only_molten_bends() {
        let r = rect(100, 100, 400, 300);
        let out = OUT.into();
        assert_eq!(Lens::new(Material::Frosted, r, out, 1.0), None);
        assert_eq!(Lens::new(Material::Smoked, r, out, 1.0), None);
        let l = Lens::new(Material::Molten, r, out, 1.0).unwrap();
        assert_eq!((l.band, l.strength, l.rim), (BAND, BEND * BAND, RIM));
        assert_eq!(l.scale, 1.0);
        assert_eq!(l.area, [0.0, 0.0, 400.0, 300.0], "every edge bends");
        assert_eq!(l.reach(), 43, "red's lookup, 6% past the 40 px bend");
    }

    #[test]
    fn edges_on_the_output_border_do_not_bend() {
        let out = OUT.into();
        let bar = Lens::new(Material::Molten, rect(0, 1040, 1920, 40), out, 1.0).unwrap();
        let away = bar.band + bar.strength;
        assert_eq!(
            bar.area,
            [-away, 0.0, 1920.0 + 2.0 * away, 40.0 + away],
            "a bottom taskbar bends along its top edge alone"
        );
        let past = Lens::new(Material::Molten, rect(-50, 900, 400, 300), out, 1.0).unwrap();
        let away = past.band + past.strength;
        assert_eq!(
            past.area,
            [-away, 0.0, 400.0 + away, 300.0 + away],
            "a window hanging off the left and bottom bends at its top and right"
        );
    }
}
