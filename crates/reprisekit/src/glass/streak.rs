//! Reflection streaks: diagonal bands of light fixed to the screen. Only Frosted glass has them.
//!
//! Glass draws them into the blurred backdrop, under the glass art. Onyx lays stronger ones over
//! the glass ([`over`]), with a dimming where a band has faded, so they show over a white backdrop
//! too, where the lifted glass has no light to gain.

use super::{Material, Settings, Style};

pub const STREAK_SLOPE: f64 = 0.767;
pub const ONYX_SLOPE: f64 = 0.738;

/// (u, brightness in levels), u rising. A band brightens what lies under it by its level and lets
/// `1 - LIGHT_ALPHA * level / 255` of it through; no light outside the stops.
#[rustfmt::skip]
pub const LIGHT: &[(f64, f64)] = &[
    (-150.0, 0.0), (-100.0, 11.0), (-60.0, 14.0), (-10.0, 15.0), (60.0, 0.0),
    (145.0, 0.0), (205.0, 14.0), (220.0, 14.0), (235.0, 0.0),
    (415.0, 0.0), (440.0, 15.0), (515.0, 14.0), (545.0, 0.0),
    (790.0, 0.0), (850.0, 12.0), (900.0, 11.0), (1030.0, 21.0), (1060.0, 19.0), (1130.0, 0.0),
    (1170.0, 0.0), (1185.0, 15.0), (1235.0, 0.0),
    (1265.0, 0.0), (1295.0, 17.0), (1330.0, 20.0), (1350.0, 16.0), (1410.0, 15.0), (1440.0, 0.0),
    (1510.0, 0.0), (1520.0, 5.0), (1530.0, 0.0),
];

pub const LIGHT_ALPHA: f64 = 0.4;

/// (u, level), u rising, up to [`ONYX_PEAK`].
#[rustfmt::skip]
pub const ONYX_LIGHT: &[(f64, f64)] = &[
    (-830.0, 0.0), (-815.0, 12.0), (-700.0, 12.0), (-600.0, 2.0), (-585.0, 14.0), (-520.0, 13.0),
    (-470.0, 11.0), (-400.0, 8.0), (-372.0, 13.0), (-330.0, 13.0), (-196.0, 2.0),
    (-182.0, 15.0), (-130.0, 16.0), (-30.0, 16.0), (110.0, 0.0),
    (128.0, 17.0), (180.0, 20.0), (192.0, 20.0), (200.0, 13.0), (225.0, 12.0), (270.0, 19.0),
    (290.0, 17.0), (330.0, 19.0), (420.0, 15.0), (520.0, 1.0),
    (532.0, 16.0), (640.0, 17.0), (790.0, 0.0),
    (802.0, 18.0), (900.0, 19.0), (1080.0, 2.0),
    (1092.0, 14.0), (1190.0, 15.0), (1330.0, 0.0),
    (1342.0, 19.0), (1460.0, 18.0), (1640.0, 1.0),
    (1652.0, 13.0), (1760.0, 12.0), (1900.0, 0.0),
];

/// (u, alpha of black in levels): the faint shadows beside the bands.
#[rustfmt::skip]
pub const SHADE: &[(f64, f64)] = &[
    (-195.0, 0.0), (-180.0, 2.0), (-160.0, 0.0),
    (350.0, 0.0), (400.0, 6.0), (420.0, 0.0),
    (540.0, 0.0), (560.0, 4.0), (600.0, 4.0), (620.0, 0.0),
    (1125.0, 0.0), (1150.0, 10.0), (1170.0, 0.0),
    (1230.0, 0.0), (1250.0, 9.0), (1268.0, 0.0),
    (1435.0, 0.0), (1450.0, 3.0), (1470.0, 0.0),
];

/// 0 outside the stops.
fn along(stops: &[(f64, f64)], u: f64) -> f64 {
    let at = stops.windows(2).find(|w| u <= w[1].0).filter(|w| u >= w[0].0);
    at.map_or(0.0, |w| w[0].1 + (w[1].1 - w[0].1) * (u - w[0].0) / (w[1].0 - w[0].0))
}

fn layer(light: f64, shade: f64, steps: f64) -> u32 {
    let a = ((LIGHT_ALPHA * light + shade) * steps).round().clamp(0.0, 255.0) as u32;
    let c = (light * steps).round().clamp(0.0, 255.0) as u32;
    a << 24 | c << 16 | c << 8 | c
}

/// The brightest of [`ONYX_LIGHT`]'s levels: glass there is not dimmed.
pub const ONYX_PEAK: f64 = 20.0;

pub const ONYX_LIGHT_SHARE: f64 = 0.5;

/// 0 to [`ONYX_PEAK`].
pub fn onyx_level(u: f64) -> f64 {
    along(ONYX_LIGHT, u)
}

/// The band's light over black for the levels it lies below [`ONYX_PEAK`].
fn onyx_layer(level: f64, steps: f64) -> u32 {
    let a = ((ONYX_PEAK - level) * steps).round().clamp(0.0, 255.0) as u32;
    let c = (ONYX_LIGHT_SHARE * level * steps).round().clamp(0.0, 255.0) as u32;
    a << 24 | c << 16 | c << 8 | c
}

/// How far the diagonals move right for each pixel down.
pub fn slope(style: Style) -> f64 {
    match style {
        Style::Glass => STREAK_SLOPE,
        Style::Onyx => ONYX_SLOPE,
    }
}

/// A style's streaks along `u`: a pixel at (x, y) shows the row at `x - slope(style) * y`.
pub struct Row {
    /// Premultiplied ARGB, [`ROW_STEPS`] steps to a level.
    pub pixels: Vec<u32>,
    /// Pixels left of `u` = 0.
    pub start: usize,
}

/// Steps to a level, so what is drawn from between a [`Row`]'s pixels rounds once, as it is
/// blended. Eight times the brightest level fits a byte.
pub const ROW_STEPS: f64 = 8.0;

/// Pixels past the screen at either end, for lookups between pixels and off the screen's edge.
const ROW_MARGIN: usize = 8;

/// For a screen of `px` pixels at `scale` px per logical px, each pixel the layer at its centre.
pub fn row(style: Style, px: (i32, i32), scale: f32) -> Row {
    let (w, h) = (px.0.max(0) as usize, px.1.max(0) as usize);
    let start = (slope(style) * h as f64).ceil() as usize + ROW_MARGIN;
    let step = 1.0 / f64::from(scale);
    let us = (0..start + w + ROW_MARGIN).map(|i| (i as f64 + 0.5 - start as f64) * step);
    Row { pixels: us.map(|u| layer_at(style, u, ROW_STEPS)).collect(), start }
}

/// The streak layer at `u` along the diagonal (screen-local logical px), premultiplied ARGB, each
/// channel times `steps`. It only brightens where a band lies, so its colour may exceed its alpha.
pub fn layer_at(style: Style, u: f64, steps: f64) -> u32 {
    match style {
        Style::Glass => layer(along(LIGHT, u), along(SHADE, u), steps),
        Style::Onyx => onyx_layer(along(ONYX_LIGHT, u), steps),
    }
}

/// Whether the streaks lie over the glass, after the backdrop is lifted for the chrome, instead of
/// in the backdrop under it.
pub fn over(s: &Settings) -> bool {
    s.style == Style::Onyx
}

pub fn shown(s: &Settings) -> bool {
    s.transparency && s.streaks && s.material == Material::Frosted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channels(px: u32) -> [i32; 4] {
        [24, 16, 8, 0].map(|s| ((px >> s) & 0xFF) as i32)
    }

    #[test]
    fn the_stops_rise_along_the_diagonal() {
        for stops in [LIGHT, SHADE, ONYX_LIGHT] {
            assert!(stops.windows(2).all(|w| w[0].0 < w[1].0), "u rises");
            assert_eq!(stops[0].1, 0.0, "a run starts dark");
            assert_eq!(stops[stops.len() - 1].1, 0.0, "and ends dark");
        }
    }

    #[test]
    fn a_band_brightens_and_a_shadow_darkens() {
        let [a, r, g, b] = channels(layer_at(Style::Glass, 1030.0, 1.0));
        assert_eq!((r, g, b), (21, 21, 21), "white at the band's level");
        assert_eq!(a, 8, "covering 0.4 of its level");
        let [a, r, ..] = channels(layer_at(Style::Glass, 1150.0, 1.0));
        assert_eq!((a, r), (10, 0), "black at the shadow's alpha");
        assert_eq!(
            channels(layer_at(Style::Glass, 175.0, 1.0))[1],
            7,
            "straight between the stops"
        );
    }

    #[test]
    fn onyxs_bands_light_at_their_peak_dim_where_faded_and_rise_sharply() {
        let onyx = |u| layer_at(Style::Onyx, u, 1.0);
        let [a, r, g, b] = channels(onyx(180.0));
        assert_eq!(
            (a, r, g, b),
            (0, 10, 10, 10),
            "half the peak's level as light, nothing covered"
        );
        let [a, r, ..] = channels(onyx(110.0));
        assert_eq!((a, r), (20, 0), "a faded band dims by the peak's level");
        let rise = channels(onyx(110.0))[0] - channels(onyx(128.0))[0];
        assert_eq!(rise, 17, "from dim to the band within 18 px");
        assert!(channels(onyx(60.0))[0] > channels(onyx(-30.0))[0], "fading towards the next edge");
        let peak = ONYX_LIGHT.iter().map(|s| s.1).fold(0.0, f64::max);
        assert_eq!(peak, ONYX_PEAK);
        let mean = |stops: &[(f64, f64)]| {
            (-800..1900).map(|u| along(stops, f64::from(u))).sum::<f64>() / 2700.0
        };
        assert!(mean(ONYX_LIGHT) > 2.0 * mean(LIGHT), "stronger than Glass's");
    }

    #[test]
    fn onyx_lays_its_streaks_over_the_glass_and_glass_under_it() {
        let onyx = Settings { style: Style::Onyx, ..Settings::default() };
        assert!(over(&onyx) && shown(&onyx));
        assert!(!over(&Settings::default()));
    }

    #[test]
    fn past_the_stops_there_is_no_streak() {
        for (u, what) in [
            (-500.0, "before the first"),
            (LIGHT[0].0, "the first stop is dark"),
            (700.0, "between bands"),
            (1600.0, "past the last"),
        ] {
            assert_eq!(layer_at(Style::Glass, u, 1.0), 0, "{what}");
        }
    }

    #[test]
    fn a_1920x1080_screen_keeps_its_streaks() {
        let pinned = |style: Style, pin: &str| {
            let p = row(style, (960, 540), 0.5).pixels;
            let hash =
                p.iter().flat_map(|v| v.to_le_bytes()).fold(0xcbf2_9ce4_8422_2325_u64, |h, b| {
                    (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3)
                });
            crate::pins::check(pin, &[("1920x1080".into(), hash)]);
        };
        pinned(Style::Onyx, "glass/onyx_streaks_1080p");
        pinned(Style::Glass, "glass/streaks_1080p");
    }

    #[test]
    fn one_row_holds_the_streaks_of_every_pixel_of_its_screen() {
        for style in [Style::Glass, Style::Onyx] {
            for (scale, px) in [(0.5, (960, 540)), (1.0, (1920, 1080)), (0.625, (641, 361))] {
                let row = row(style, px, scale);
                let slope = slope(style);
                let across = f64::from(px.0) + slope * f64::from(px.1);
                assert!((row.pixels.len() as f64) < across + 20.0, "one row");
                for (x, y) in [(0, 0), (px.0 - 1, 0), (0, px.1 - 1), (px.0 / 2, px.1 / 3)] {
                    let along = f64::from(x) + 0.5 - slope * (f64::from(y) + 0.5);
                    let i = (along + row.start as f64).floor() as usize;
                    let u = (i as f64 + 0.5 - row.start as f64) / f64::from(scale);
                    assert_eq!(
                        row.pixels[i],
                        layer_at(style, u, ROW_STEPS),
                        "{style:?} ({x}, {y})"
                    );
                }
            }
        }
    }

    #[test]
    fn only_translucent_frosted_glass_with_streaks_on_shows_them() {
        let on = Settings::default();
        for (s, want) in [
            (on, true),
            (Settings { material: Material::Smoked, ..on }, false),
            (Settings { material: Material::Molten, ..on }, false),
            (Settings { transparency: false, ..on }, false),
            (Settings { streaks: false, ..on }, false),
        ] {
            assert_eq!(shown(&s), want, "{s:?}");
        }
    }
}
