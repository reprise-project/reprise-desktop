//! The white point of a colour temperature and the gamma ramp that shifts the screen to it, on top
//! of a profile's calibration curves.

use reprisefs::icc::Vcgt;

pub const NEUTRAL: u32 = 6500;

/// Kelvin with its green and blue, red being 1; straight lines join them.
const WHITE: [(u32, f64, f64); 8] = [
    (1700, 0.499, 0.0),
    (1900, 0.534, 0.0),
    (2300, 0.603, 0.233),
    (2700, 0.673, 0.352),
    (3400, 0.768, 0.511),
    (4500, 0.881, 0.718),
    (5500, 0.951, 0.875),
    (NEUTRAL, 1.0, 1.0),
];

/// Relative red, green and blue, the largest being 1.
pub fn whitepoint(kelvin: u32) -> [f64; 3] {
    let k = kelvin.clamp(WHITE[0].0, NEUTRAL);
    let i = WHITE[1..].partition_point(|w| w.0 < k);
    let ((k0, g0, b0), (k1, g1, b1)) = (WHITE[i], WHITE[i + 1]);
    let at = f64::from(k - k0) / f64::from(k1 - k0);
    [1.0, g0 + at * (g1 - g0), b0 + at * (b1 - b0)]
}

/// `size` entries per channel (red, green, blue): each channel's calibration curve (`curves`, else
/// a straight line) scaled by `kelvin`'s gain. None when neither changes anything.
pub fn ramp(size: usize, kelvin: Option<u32>, curves: Option<&Vcgt>) -> Option<Vec<u16>> {
    if kelvin.is_none() && curves.is_none() {
        return None;
    }
    let wp = whitepoint(kelvin.unwrap_or(NEUTRAL));
    let mut out = Vec::with_capacity(size * 3);
    for (c, gain) in wp.into_iter().enumerate() {
        for i in 0..size {
            let x = if size > 1 { i as f64 / (size - 1) as f64 } else { 1.0 };
            let v = curves.map_or(x, |k| k.value(c, x));
            out.push((u16::MAX as f64 * v * gain) as u16);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 0.02)
    }

    #[test]
    fn six_thousand_five_hundred_kelvin_is_white() {
        assert_eq!(whitepoint(6500), [1.0, 1.0, 1.0]);
        let r = ramp(256, Some(6500), None).unwrap();
        assert_eq!(r.len(), 768);
        assert_eq!((r[0], r[255], r[511], r[767]), (0, 65535, 65535, 65535));
    }

    #[test]
    fn warm_temperatures_keep_red_and_cut_blue() {
        for (k, want) in [
            (4000, [1.0, 0.8360, 0.6264]),
            (3400, [1.0, 0.7683, 0.5111]),
            (2500, [1.0, 0.6393, 0.2951]),
            (1900, [1.0, 0.5342, 0.0]),
        ] {
            let got = whitepoint(k);
            assert!(near(got, want), "{k} K: {got:?}, want {want:?}");
        }
        let blues: Vec<f64> = (25..=65).map(|h| whitepoint(h * 100)[2]).collect();
        assert!(blues.windows(2).all(|w| w[0] <= w[1] + 1e-9), "{blues:?}");
    }

    #[test]
    fn a_ramp_scales_each_channel_by_its_gain() {
        let r = ramp(4, Some(4000), None).unwrap();
        let wp = whitepoint(4000);
        assert_eq!(&r[0..4], &[0, 21845, 43690, 65535]);
        assert_eq!(r[7], (65535.0 * wp[1]) as u16);
        assert_eq!(r[11], (65535.0 * wp[2]) as u16);
        assert_eq!(r[8], 0);
    }

    fn curves() -> Vcgt {
        Vcgt::Table { entries: 2, data: vec![0.0, 0.8, 0.1, 1.0, 0.0, 0.5] }
    }

    #[test]
    fn no_warmth_and_no_profile_leave_the_table_alone() {
        assert_eq!(ramp(256, None, None), None);
    }

    #[test]
    fn a_profile_alone_puts_its_curves_in_the_table() {
        let r = ramp(3, None, Some(&curves())).unwrap();
        assert_eq!(&r[0..3], &[0, 26214, 52428], "red 0 to 0.8");
        assert_eq!(&r[3..6], &[6553, 36044, 65535], "green 0.1 to 1");
        assert_eq!(&r[6..9], &[0, 16383, 32767], "blue 0 to 0.5");
    }

    #[test]
    fn night_light_scales_each_calibrated_channel_by_its_gain() {
        let k = 3400;
        let wp = whitepoint(k);
        let r = ramp(3, Some(k), Some(&curves())).unwrap();
        let c = curves();
        for ch in 0..3 {
            for i in 0..3 {
                let want = (65535.0 * c.value(ch, i as f64 / 2.0) * wp[ch]) as u16;
                assert_eq!(r[ch * 3 + i], want, "channel {ch} entry {i}");
            }
        }
    }
}
