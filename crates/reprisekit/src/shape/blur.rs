//! Softening a coverage field, as a shadow is cast from a shape's outline.

/// `cov`, `w` x `h` device pixels row by row, blurred by a Gaussian of standard deviation `sigma`
/// device px (out to three of them), pixels past the field counting as clear. A `sigma` that is
/// not a positive finite number leaves the field as it is.
pub fn blur(cov: &[f64], w: usize, h: usize, sigma: f64) -> Vec<f64> {
    assert_eq!(cov.len(), w * h, "a {w}x{h} field");
    if !(sigma > 0.0 && sigma.is_finite()) {
        return cov.to_vec();
    }
    let r = (sigma * 3.0).ceil() as usize;
    let weights: Vec<f64> = (0..=2 * r)
        .map(|i| {
            let o = i as f64 - r as f64;
            (-(o * o) / (2.0 * sigma * sigma)).exp()
        })
        .collect();
    let total: f64 = weights.iter().sum();
    let weights: Vec<f64> = weights.iter().map(|k| k / total).collect();
    // One pass along a line of `len` values `step` apart from `at`.
    let pass = |src: &[f64], dst: &mut [f64], at: usize, len: usize, step: usize| {
        for i in 0..len {
            let lo = i.saturating_sub(r);
            let hi = (i + r).min(len - 1);
            dst[at + i * step] = (lo..=hi)
                .map(|j| src[at + j * step] * weights[j + r - i])
                .sum();
        }
    };
    let mut across = vec![0.0; w * h];
    for y in 0..h {
        pass(cov, &mut across, y * w, w, 1);
    }
    let mut out = vec![0.0; w * h];
    for x in 0..w {
        pass(&across, &mut out, x, h, w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blurred_spot_keeps_its_weight_and_spreads_evenly() {
        let (w, h) = (21, 15);
        let mut cov = vec![0.0; w * h];
        cov[7 * w + 10] = 1.0;
        let out = blur(&cov, w, h, 1.5);
        let total: f64 = out.iter().sum();
        assert!((total - 1.0).abs() < 1e-9, "the weight kept: {total}");
        let at = |x: usize, y: usize| out[y * w + x];
        assert!(at(10, 7) > at(11, 7) && at(11, 7) > at(12, 7), "falls away");
        assert!((at(8, 7) - at(12, 7)).abs() < 1e-12, "left as right");
        assert!((at(10, 5) - at(12, 7)).abs() < 1e-12, "up as across");
        assert_eq!(at(0, 7), 0.0, "nothing past three deviations");
    }

    #[test]
    fn a_blurred_edge_is_half_shaded_on_its_line() {
        let (w, h) = (40, 15);
        let cov: Vec<f64> = (0..w * h)
            .map(|i| if i % w < 20 { 1.0 } else { 0.0 })
            .collect();
        let out = blur(&cov, w, h, 2.0);
        let row = |x: usize| out[7 * w + x];
        assert!(
            (row(19) + row(20) - 1.0).abs() < 1e-9,
            "the pixels astride the edge share it"
        );
        assert!(row(10) > 0.999 && row(30) < 0.001, "flat far from it");
        assert_eq!(blur(&cov, w, h, 0.0), cov, "no softening");
        for odd in [f64::INFINITY, f64::NAN, -1.0] {
            assert_eq!(blur(&cov, w, h, odd), cov, "{odd} leaves it");
        }
    }
}
