//! Picture operations on straight-alpha RGBA: resizing with a choice of filter and the colour
//! and focus effects. Pure functions with no I/O, for Paint and the Image Viewer.
//!
//! Resampling and blur work on premultiplied colour, so a transparent pixel's hidden colour
//! never bleeds into its neighbours; the colour effects and sharpen leave alpha as it is.
//! [`Effect::cost`] and the `*_bytes` estimates let a caller budget the work before it runs.

use image::imageops::{self, FilterType};
use image::{Rgba32FImage, RgbaImage};

/// How [`resize`] draws each new pixel from the old ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Filter {
    /// The old pixel under the new one's centre: hard edges, for pixel art.
    #[default]
    Nearest,
    /// Triangle (linear) weighting of the neighbours.
    Bilinear,
    /// Catmull-Rom cubic weighting.
    Bicubic,
    Lanczos3,
}

impl Filter {
    pub const ALL: [Filter; 4] = [
        Filter::Nearest,
        Filter::Bilinear,
        Filter::Bicubic,
        Filter::Lanczos3,
    ];

    fn kind(self) -> FilterType {
        match self {
            Filter::Nearest => FilterType::Nearest,
            Filter::Bilinear => FilterType::Triangle,
            Filter::Bicubic => FilterType::CatmullRom,
            Filter::Lanczos3 => FilterType::Lanczos3,
        }
    }
}

/// One effect with its settings, for a caller that picks the effect at run time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Invert,
    Grayscale,
    Sepia,
    /// Both in -100..=100; 0 and 0 leave the picture as it is.
    BrightnessContrast {
        brightness: i32,
        contrast: i32,
    },
    /// Radius in pixels.
    Blur {
        radius: u32,
    },
    /// Radius in pixels, amount in percent.
    Sharpen {
        radius: u32,
        amount: u32,
    },
    /// Degrees round the colour wheel.
    HueShift {
        degrees: i32,
    },
}

impl Effect {
    /// Rough work for a picture of `pixels`, in channel taps: a caller's budget for running the
    /// effect at once against later or on a worker.
    pub fn cost(self, pixels: u64) -> u64 {
        let per_pixel = match self {
            Effect::Blur { radius } | Effect::Sharpen { radius, .. } => blur_taps(radius),
            _ => 1,
        };
        pixels.saturating_mul(per_pixel)
    }

    /// The memory the effect works in beyond its input, for a picture of `pixels`.
    pub fn bytes(self, pixels: u64) -> u64 {
        let per_pixel = match self {
            Effect::Blur { radius } => blur_bytes(radius),
            Effect::Sharpen { radius, .. } => blur_bytes(radius) + 4,
            _ => 4,
        };
        pixels.saturating_mul(per_pixel)
    }

    pub fn apply(self, img: &mut RgbaImage) {
        match self {
            Effect::Invert => invert(img),
            Effect::Grayscale => grayscale(img),
            Effect::Sepia => sepia(img),
            Effect::BrightnessContrast {
                brightness,
                contrast,
            } => brightness_contrast(img, brightness, contrast),
            Effect::Blur { radius } => *img = blur(img, radius),
            Effect::Sharpen { radius, amount } => *img = sharpen(img, radius, amount),
            Effect::HueShift { degrees } => hue_shift(img, degrees),
        }
    }
}

/// Radii above this blur through three box passes, whose cost does not grow with the radius.
const BOX_FROM: u32 = 5;

/// Premultiplied f32 copy, the Gaussian's f32 transient and output, and the straight result.
const BLUR_BYTES: u64 = 16 + 32 + 16 + 4;

/// Premultiplied f32 copy, the box passes' two f32 buffers, and the straight result.
const BOX_BYTES: u64 = 16 + 16 + 16 + 4;

fn blur_bytes(radius: u32) -> u64 {
    match radius > BOX_FROM {
        true => BOX_BYTES,
        false => BLUR_BYTES,
    }
}

fn blur_taps(radius: u32) -> u64 {
    match radius {
        0 => 1,
        r if r > BOX_FROM => 12,
        r => 2 * (2 * u64::from(r) + 1),
    }
}

/// `img` stretched to `w`x`h` (each at least 1). The same size returns a copy.
pub fn resize(img: &RgbaImage, w: u32, h: u32, filter: Filter) -> RgbaImage {
    let (w, h) = (w.max(1), h.max(1));
    if (w, h) == img.dimensions() {
        return img.clone();
    }
    if filter == Filter::Nearest {
        let (sw, sh) = (u64::from(img.width()), u64::from(img.height()));
        let at = |o: u32, n: u32, s: u64| ((2 * u64::from(o) + 1) * s / (2 * u64::from(n))) as u32;
        return RgbaImage::from_fn(w, h, |x, y| *img.get_pixel(at(x, w, sw), at(y, h, sh)));
    }
    straight(&imageops::resize(&premultiplied(img), w, h, filter.kind()))
}

/// The most memory a resize or effect works in, beside the picture it starts from.
pub const WORK_CAP: u64 = 3 << 30;

/// [`WORK_CAP`], or half of `mem_total` bytes when that is less.
pub fn work_cap(mem_total: Option<u64>) -> u64 {
    mem_total.map_or(WORK_CAP, |m| (m / 2).min(WORK_CAP))
}

/// The memory [`resize`] works in, for a `from` picture stretched to `to`.
pub fn resize_bytes(from: (u32, u32), to: (u32, u32), filter: Filter) -> u64 {
    let px = |(w, h): (u32, u32)| u64::from(w) * u64::from(h);
    if filter == Filter::Nearest {
        return 4 * px(to);
    }
    16 * px(from) + 16 * px((from.0, to.1)) + 20 * px(to)
}

pub fn invert(img: &mut RgbaImage) {
    map_rgb(img, |[r, g, b]| [255 - r, 255 - g, 255 - b]);
}

/// Each pixel's luma (Rec. 709 weights) in all three channels.
pub fn grayscale(img: &mut RgbaImage) {
    map_rgb(img, |[r, g, b]| {
        let l =
            ((2126 * u32::from(r) + 7152 * u32::from(g) + 722 * u32::from(b) + 5000) / 10000) as u8;
        [l, l, l]
    });
}

pub fn sepia(img: &mut RgbaImage) {
    const M: [[f32; 3]; 3] = [
        [0.393, 0.769, 0.189],
        [0.349, 0.686, 0.168],
        [0.272, 0.534, 0.131],
    ];
    map_rgb(img, |p| {
        let [r, g, b] = p.map(f32::from);
        M.map(|[kr, kg, kb]| to_u8(kr * r + kg * g + kb * b))
    });
}

/// `brightness` above 0 moves each channel that share of the way to white, below 0 towards black;
/// `contrast` then tilts the channels about the middle grey, from flat grey at -100 to a hard
/// threshold at 100. Both are clamped to -100..=100.
pub fn brightness_contrast(img: &mut RgbaImage, brightness: i32, contrast: i32) {
    let b = brightness.clamp(-100, 100) as f32 / 100.0;
    let angle = (contrast.clamp(-100, 100) + 100) as f32 * 0.45;
    let slant = angle.min(89.99).to_radians().tan();
    let lut: [u8; 256] = std::array::from_fn(|v| {
        let x = v as f32 / 255.0;
        let x = if b < 0.0 {
            x * (1.0 + b)
        } else {
            x + (1.0 - x) * b
        };
        to_u8(((x - 0.5) * slant + 0.5) * 255.0)
    });
    map_rgb(img, |p| p.map(|c| lut[usize::from(c)]));
}

/// Every colour turned `degrees` round the hue circle, keeping its saturation and value.
pub fn hue_shift(img: &mut RgbaImage, degrees: i32) {
    let turn = degrees.rem_euclid(360) as f32 / 60.0;
    map_rgb(img, |p| {
        let [r, g, b] = p.map(f32::from);
        let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
        let c = hi - lo;
        if c == 0.0 {
            return p;
        }
        let h = if hi == r {
            ((g - b) / c).rem_euclid(6.0)
        } else if hi == g {
            (b - r) / c + 2.0
        } else {
            (r - g) / c + 4.0
        };
        let h = (h + turn).rem_euclid(6.0);
        let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        [to_u8(r + lo), to_u8(g + lo), to_u8(b + lo)]
    });
}

/// A Gaussian blur reaching `radius` pixels, approximated by box passes past a few pixels; 0
/// returns a copy.
pub fn blur(img: &RgbaImage, radius: u32) -> RgbaImage {
    if radius == 0 {
        return img.clone();
    }
    straight(&blurred(&premultiplied(img), radius))
}

/// An unsharp mask: each colour pushed away from a [`blur`] of `radius` by `amount` percent of
/// the difference. Alpha stays as it is; an `amount` or `radius` of 0 returns a copy.
pub fn sharpen(img: &RgbaImage, radius: u32, amount: u32) -> RgbaImage {
    if radius == 0 || amount == 0 {
        return img.clone();
    }
    let k = amount as f32 / 100.0;
    let soft = blurred(&premultiplied(img), radius);
    let mut out = img.clone();
    for (p, s) in out.pixels_mut().zip(soft.pixels()) {
        if p[3] == 0 || s[3] <= 0.0 {
            continue;
        }
        // Against the blur's straight colour, so the transparency beside a rim does not count
        // as darker.
        for i in 0..3 {
            let c = f32::from(p[i]) / 255.0;
            p[i] = to_u8((c + k * (c - s[i] / s[3])) * 255.0);
        }
    }
    out
}

fn blurred(img: &Rgba32FImage, radius: u32) -> Rgba32FImage {
    if radius > BOX_FROM {
        return box_blurred(img, gauss_sigma(radius));
    }
    imageops::blur_advanced(
        img,
        imageops::GaussianBlurParameters::new_from_radius(radius as f32),
    )
}

/// The sigma `GaussianBlurParameters::new_from_radius` gives `radius`.
fn gauss_sigma(radius: u32) -> f32 {
    0.3 * (radius as f32 - 1.0) + 0.8
}

/// Three box passes each way whose combined spread is `sigma` (Kovesi's widths), edges
/// replicated.
fn box_blurred(img: &Rgba32FImage, sigma: f32) -> Rgba32FImage {
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return img.clone();
    }
    let mut a = img.as_raw().clone();
    let mut b = vec![0.0; a.len()];
    for r in box_radii(sigma) {
        box_rows(&a, &mut b, w, r);
        box_columns(&b, &mut a, w, h, r);
    }
    Rgba32FImage::from_raw(img.width(), img.height(), a).unwrap_or_else(|| img.clone())
}

fn box_radii(sigma: f32) -> [usize; 3] {
    let n = 3.0;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut lo = ideal.floor();
    if lo % 2.0 == 0.0 {
        lo -= 1.0;
    }
    let lo = lo.max(1.0);
    let m =
        ((12.0 * sigma * sigma - n * lo * lo - 4.0 * n * lo - 3.0 * n) / (-4.0 * lo - 4.0)).round();
    std::array::from_fn(|i| {
        let width = if (i as f32) < m { lo } else { lo + 2.0 };
        ((width - 1.0) / 2.0) as usize
    })
}

/// A box of radius `r` along each row of a `w` pixels wide RGBA picture.
fn box_rows(src: &[f32], dst: &mut [f32], w: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    for (src, dst) in src.chunks_exact(4 * w).zip(dst.chunks_exact_mut(4 * w)) {
        let at = |i: usize, c: usize| 4 * i.min(w - 1) + c;
        for c in 0..4 {
            let mut sum = src[at(0, c)] * r as f32;
            for i in 0..=r {
                sum += src[at(i, c)];
            }
            for i in 0..w {
                dst[at(i, c)] = sum * norm;
                sum += src[at(i + r + 1, c)] - src[at(i.saturating_sub(r), c)];
            }
        }
    }
}

/// A box of radius `r` down each column of a `w` x `h` RGBA picture, swept a row at a time with
/// a running sum per column so each step reads whole rows.
fn box_columns(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let norm = 1.0 / (2 * r + 1) as f32;
    let row = |y: usize| &src[4 * w * y.min(h - 1)..][..4 * w];
    let mut sum: Vec<f32> = row(0).iter().map(|v| v * r as f32).collect();
    for y in 0..=r {
        sum.iter_mut().zip(row(y)).for_each(|(s, v)| *s += v);
    }
    for (y, out) in dst.chunks_exact_mut(4 * w).enumerate() {
        let (add, sub) = (row(y + r + 1), row(y.saturating_sub(r)));
        for (((o, s), a), d) in out.iter_mut().zip(&mut sum).zip(add).zip(sub) {
            *o = *s * norm;
            *s += a - d;
        }
    }
}

fn map_rgb(img: &mut RgbaImage, f: impl Fn([u8; 3]) -> [u8; 3]) {
    for p in img.pixels_mut() {
        let [r, g, b, a] = p.0;
        let [r, g, b] = f([r, g, b]);
        p.0 = [r, g, b, a];
    }
}

fn to_u8(v: f32) -> u8 {
    v.round().clamp(0.0, 255.0) as u8
}

/// Premultiplied, each channel in 0..=1.
fn premultiplied(img: &RgbaImage) -> Rgba32FImage {
    let mut out = Rgba32FImage::new(img.width(), img.height());
    for (o, p) in out.pixels_mut().zip(img.pixels()) {
        let a = f32::from(p[3]) / 255.0;
        o.0 = [
            f32::from(p[0]) / 255.0 * a,
            f32::from(p[1]) / 255.0 * a,
            f32::from(p[2]) / 255.0 * a,
            a,
        ];
    }
    out
}

/// Back from [`premultiplied`]; a pixel with no alpha left is transparent black.
fn straight(img: &Rgba32FImage) -> RgbaImage {
    let mut out = RgbaImage::new(img.width(), img.height());
    for (o, p) in out.pixels_mut().zip(img.pixels()) {
        let a = p[3].clamp(0.0, 1.0);
        let alpha = to_u8(a * 255.0);
        o.0 = if alpha == 0 {
            [0; 4]
        } else {
            let c = |v: f32| to_u8((v / a).clamp(0.0, 1.0) * 255.0);
            [c(p[0]), c(p[1]), c(p[2]), alpha]
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn pic(w: u32, px: &[[u8; 4]]) -> RgbaImage {
        RgbaImage::from_fn(w, px.len() as u32 / w, |x, y| {
            Rgba(px[(y * w + x) as usize])
        })
    }

    fn px(img: &RgbaImage) -> Vec<[u8; 4]> {
        img.pixels().map(|p| p.0).collect()
    }

    /// Colours with each alpha, including a transparent pixel that keeps a colour.
    fn sample() -> RgbaImage {
        pic(
            3,
            &[
                [200, 100, 50, 255],
                [10, 220, 90, 128],
                [0, 0, 255, 1],
                [255, 255, 255, 255],
                [0, 0, 0, 255],
                [77, 77, 77, 0],
            ],
        )
    }

    fn colour_effects() -> [Effect; 6] {
        [
            Effect::Invert,
            Effect::Grayscale,
            Effect::Sepia,
            Effect::BrightnessContrast {
                brightness: 40,
                contrast: -30,
            },
            Effect::HueShift { degrees: 120 },
            Effect::Sharpen {
                radius: 2,
                amount: 150,
            },
        ]
    }

    #[test]
    fn identity_settings_return_the_picture_exactly() {
        let src = sample();
        for e in [
            Effect::BrightnessContrast {
                brightness: 0,
                contrast: 0,
            },
            Effect::Blur { radius: 0 },
            Effect::Sharpen {
                radius: 3,
                amount: 0,
            },
            Effect::HueShift { degrees: 0 },
            Effect::HueShift { degrees: 360 },
        ] {
            let mut img = src.clone();
            e.apply(&mut img);
            assert_eq!(px(&img), px(&src), "{e:?} leaves every pixel as it was");
        }
        for f in Filter::ALL {
            assert_eq!(
                px(&resize(&src, 3, 2, f)),
                px(&src),
                "{f:?} at the same size"
            );
        }
    }

    #[test]
    fn colour_effects_leave_alpha_alone() {
        let src = sample();
        let alpha: Vec<u8> = src.pixels().map(|p| p[3]).collect();
        for e in colour_effects() {
            let mut img = src.clone();
            e.apply(&mut img);
            let got: Vec<u8> = img.pixels().map(|p| p[3]).collect();
            assert_eq!(got, alpha, "{e:?} keeps each pixel's alpha");
        }
    }

    #[test]
    fn invert_takes_each_channel_from_255() {
        let mut img = pic(2, &[[200, 100, 50, 9], [0, 255, 1, 255]]);
        invert(&mut img);
        assert_eq!(px(&img), [[55, 155, 205, 9], [255, 0, 254, 255]]);
    }

    #[test]
    fn grayscale_weighs_green_most_and_keeps_greys() {
        let mut img = pic(
            4,
            &[
                [255, 0, 0, 255],
                [0, 255, 0, 255],
                [0, 0, 255, 255],
                [93, 93, 93, 255],
            ],
        );
        grayscale(&mut img);
        assert_eq!(
            px(&img),
            [
                [54, 54, 54, 255],
                [182, 182, 182, 255],
                [18, 18, 18, 255],
                [93, 93, 93, 255]
            ]
        );
    }

    #[test]
    fn sepia_tints_white_and_grey_brown() {
        let mut img = pic(
            3,
            &[[255, 255, 255, 255], [100, 100, 100, 255], [0, 0, 0, 255]],
        );
        sepia(&mut img);
        assert_eq!(
            px(&img),
            [[255, 255, 239, 255], [135, 120, 94, 255], [0, 0, 0, 255]]
        );
    }

    #[test]
    fn brightness_and_contrast_move_the_channels() {
        let src = pic(
            3,
            &[[1, 63, 255, 255], [128, 128, 128, 255], [200, 30, 100, 255]],
        );
        let run = |b, c| {
            let mut img = src.clone();
            brightness_contrast(&mut img, b, c);
            px(&img)
        };
        assert_eq!(run(100, 0), [[255; 4]; 3], "full brightness is white");
        assert_eq!(run(-100, 0), [[0, 0, 0, 255]; 3], "no brightness is black");
        assert_eq!(run(50, 0)[0], [128, 159, 255, 255], "half way to white");
        assert_eq!(
            run(0, -100),
            [[128, 128, 128, 255]; 3],
            "no contrast is flat grey"
        );
        assert_eq!(
            run(0, 100),
            [[0, 0, 255, 255], [255, 255, 255, 255], [255, 0, 0, 255]],
            "full contrast splits each channel at the middle"
        );
    }

    #[test]
    fn hue_shift_turns_the_primaries_and_leaves_greys() {
        let mut img = pic(3, &[[255, 0, 0, 255], [0, 128, 0, 77], [90, 90, 90, 255]]);
        hue_shift(&mut img, 120);
        assert_eq!(
            px(&img),
            [[0, 255, 0, 255], [0, 0, 128, 77], [90, 90, 90, 255]]
        );
        hue_shift(&mut img, -240);
        assert_eq!(
            px(&img),
            [[0, 0, 255, 255], [128, 0, 0, 77], [90, 90, 90, 255]]
        );
    }

    #[test]
    fn blur_spreads_a_dot_and_keeps_a_flat_colour() {
        let mut dot = vec![[0, 0, 0, 255]; 25];
        dot[12] = [255, 255, 255, 255];
        let out = blur(&pic(5, &dot), 1);
        let at = |x: u32, y: u32| out.get_pixel(x, y)[0];
        assert!(
            at(2, 2) < 255 && at(2, 2) > at(1, 2),
            "the centre is the peak"
        );
        assert!(
            at(1, 2) > 0 && at(1, 2) == at(3, 2) && at(1, 2) == at(2, 1),
            "spread evenly"
        );
        assert_eq!(at(0, 0), 0, "a radius of 1 does not reach the corner");
        let flat = pic(2, &[[40, 80, 120, 200]; 4]);
        assert_eq!(px(&blur(&flat, 3)), px(&flat));
    }

    #[test]
    fn blur_does_not_bleed_a_transparent_pixels_colour() {
        let img = pic(2, &[[255, 0, 0, 255], [0, 255, 0, 0]]);
        let out = blur(&img, 1);
        for p in out.pixels() {
            assert_eq!(p[1], 0, "no green from the transparent pixel");
        }
        assert!(out.get_pixel(1, 0)[3] > 0 && out.get_pixel(1, 0)[0] == 255);
    }

    #[test]
    fn a_large_blur_stays_close_to_the_exact_gaussian() {
        let img = RgbaImage::from_fn(40, 40, |x, y| {
            Rgba(if (x / 8 + y / 8) % 2 == 0 {
                [255, 200, 0, 255]
            } else {
                [0, 40, 90, 255]
            })
        });
        let pre = premultiplied(&img);
        let exact = straight(&imageops::blur_advanced(
            &pre,
            imageops::GaussianBlurParameters::new_from_radius(8.0),
        ));
        let boxed = blur(&img, 8);
        let worst = exact
            .pixels()
            .zip(boxed.pixels())
            .flat_map(|(a, b)| (0..4).map(move |i| a[i].abs_diff(b[i])))
            .max();
        assert!(
            worst.is_some_and(|d| d <= 8),
            "worst channel difference {worst:?}"
        );
        let flat = pic(3, &[[40, 80, 120, 200]; 9]);
        assert_eq!(px(&blur(&flat, 20)), px(&flat));
    }

    #[test]
    fn sharpen_keeps_a_flat_colour_beside_transparency() {
        let mut src = vec![[0, 0, 0, 0]; 25];
        for i in [6, 7, 8, 11, 12, 13, 16, 17, 18] {
            src[i] = [128, 60, 200, 255];
        }
        let out = sharpen(&pic(5, &src), 2, 100);
        assert_eq!(
            px(&out),
            src,
            "no light rim and no colour on the transparent pixels"
        );
    }

    #[test]
    fn sharpen_steepens_an_edge() {
        let row = [
            [100, 100, 100, 255],
            [100, 100, 100, 255],
            [150, 150, 150, 255],
            [150, 150, 150, 255],
        ];
        let out = px(&sharpen(&pic(4, &row), 1, 100));
        assert!(out[1][0] < 100 && out[2][0] > 150, "{out:?}");
        assert_eq!((out[0][3], out[3][3]), (255, 255));
    }

    #[test]
    fn resize_by_nearest_keeps_hard_edges() {
        let b = [0, 0, 0, 255];
        let w = [255, 255, 255, 255];
        let img = pic(2, &[b, w, w, b]);
        assert_eq!(
            px(&resize(&img, 4, 2, Filter::Nearest)),
            [b, b, w, w, w, w, b, b]
        );
        let big = resize(&img, 4, 4, Filter::Nearest);
        assert_eq!(px(&resize(&big, 2, 2, Filter::Nearest)), px(&img));
        let row = pic(3, &[b, w, [9, 9, 9, 9]]);
        assert_eq!(
            px(&resize(&row, 7, 1, Filter::Nearest)),
            [b, b, w, w, w, [9, 9, 9, 9], [9, 9, 9, 9]],
            "each new pixel takes the old one under its centre"
        );
    }

    #[test]
    fn costs_grow_with_the_radius_only_up_to_the_box_passes() {
        let px = 1_000_000;
        assert_eq!(Effect::Grayscale.cost(px), px);
        assert_eq!(Effect::Blur { radius: 2 }.cost(px), 10 * px);
        assert_eq!(
            Effect::Blur { radius: 100 }.cost(px),
            Effect::Blur { radius: 6 }.cost(px)
        );
        assert!(
            Effect::Sharpen {
                radius: 3,
                amount: 50
            }
            .bytes(px)
                > Effect::Sepia.bytes(px)
        );
        assert!(
            resize_bytes((100, 100), (200, 200), Filter::Lanczos3)
                > resize_bytes((100, 100), (200, 200), Filter::Nearest)
        );
    }

    #[test]
    fn smooth_filters_blend_and_differ() {
        let b = [0, 0, 0, 255];
        let w = [255, 255, 255, 255];
        let img = pic(4, &[b, b, w, w]);
        let mut seen = Vec::new();
        for f in [Filter::Bilinear, Filter::Bicubic, Filter::Lanczos3] {
            let out = px(&resize(&img, 9, 1, f));
            assert!(
                out.iter().any(|p| p[0] > 0 && p[0] < 255),
                "{f:?} draws an in-between grey"
            );
            assert!(
                out.iter().all(|p| p[3] == 255),
                "{f:?} keeps an opaque picture opaque"
            );
            seen.push(out);
        }
        assert_ne!(seen[0], seen[1]);
        assert_ne!(seen[1], seen[2]);
    }
}
