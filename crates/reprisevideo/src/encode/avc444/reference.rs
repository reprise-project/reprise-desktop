//! What a client makes of the two views, sample by sample as the specification has it, for the tests
//! of the split.

use super::super::colour;
use super::{AuxLayout, MACROBLOCK};
use crate::stream::{ABGR8888, XBGR8888};

/// In the [`colour`] YUV, each plane `width * height` bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Planes444 {
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// `width * height` luma bytes, then `height / 2` rows of `width` bytes of interleaved U and V.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nv12 {
    pub y: Vec<u8>,
    pub uv: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Planes444 {
    pub fn from_rgb(
        data: &[u8],
        stride: usize,
        (width, height): (u32, u32),
        fourcc: u32,
    ) -> Planes444 {
        let rgb_first = matches!(fourcc, XBGR8888 | ABGR8888);
        let len = (width * height) as usize;
        let mut p = Planes444 {
            y: Vec::with_capacity(len),
            u: Vec::with_capacity(len),
            v: Vec::with_capacity(len),
            width,
            height,
        };
        for row in 0..height as usize {
            for &[a, g, c, _] in data[row * stride..][..width as usize * 4].as_chunks::<4>().0 {
                let (r, b) = if rgb_first { (a, c) } else { (c, a) };
                let [y, u, v] = colour::yuv(r, g, b);
                p.y.push(y);
                p.u.push(u);
                p.v.push(v);
            }
        }
        p
    }
}

/// Whether auxiliary luma row `row` carries V, and which row: in each macroblock row, rows 0
/// to 7 hold the odd U rows (B4) and rows 8 to 15 the odd V rows (B5).
fn aux_luma_source(row: usize) -> (bool, usize) {
    let half = MACROBLOCK as usize / 2;
    let (top, within) = (row - row % (2 * half), row % (2 * half));
    let is_v = within >= half;
    (is_v, top + 2 * (within % half) + 1)
}

pub fn combine(layout: AuxLayout, main: &Nv12, aux: &Nv12) -> Planes444 {
    match layout {
        AuxLayout::V1 => combine_v1(main, aux),
        AuxLayout::V2 => combine_v2(main, aux),
    }
}

/// What a client rebuilds, at the views' size. Always takes the reverse filter's value, skipping
/// the spec's optional threshold of 30.
pub fn combine_v1(main: &Nv12, aux: &Nv12) -> Planes444 {
    assert_eq!((main.width, main.height), (aux.width, aux.height));
    let (w, h) = (main.width as usize, main.height as usize);
    let mut u = vec![0; w * h];
    let mut v = vec![0; w * h];
    for row in 0..h {
        let (is_v, to) = aux_luma_source(row);
        let plane = if is_v { &mut v } else { &mut u };
        plane[to * w..][..w].copy_from_slice(&aux.y[row * w..][..w]);
    }
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let c = y / 2 * w + x;
            u[y * w + x + 1] = aux.uv[c];
            v[y * w + x + 1] = aux.uv[c + 1];
        }
    }
    reverse_filter(main, u, v)
}

/// [`combine_v1`] for v2 views, by B4 to B9.
pub fn combine_v2(main: &Nv12, aux: &Nv12) -> Planes444 {
    assert_eq!((main.width, main.height), (aux.width, aux.height));
    let (w, h) = (main.width as usize, main.height as usize);
    let (half, quarter) = (w / 2, w / 4);
    let mut u = vec![0; w * h];
    let mut v = vec![0; w * h];
    for y in 0..h {
        for x in 0..half {
            u[y * w + 2 * x + 1] = aux.y[y * w + x];
            v[y * w + 2 * x + 1] = aux.y[y * w + half + x];
        }
    }
    for y in 0..h / 2 {
        let (row, c) = ((2 * y + 1) * w, y * w);
        for x in 0..quarter {
            u[row + 4 * x] = aux.uv[c + 2 * x];
            v[row + 4 * x] = aux.uv[c + 2 * (quarter + x)];
            u[row + 4 * x + 2] = aux.uv[c + 2 * x + 1];
            v[row + 4 * x + 2] = aux.uv[c + 2 * (quarter + x) + 1];
        }
    }
    reverse_filter(main, u, v)
}

/// `main`'s luma with `u` and `v`, whose even-row, even-column samples come from the main
/// view's 2x2 average and the block's other three.
fn reverse_filter(main: &Nv12, mut u: Vec<u8>, mut v: Vec<u8>) -> Planes444 {
    let (w, h) = (main.width as usize, main.height as usize);
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let c = y / 2 * w + x;
            let (at, right, below) = (y * w + x, y * w + x + 1, (y + 1) * w + x);
            for (plane, average) in [(&mut u, main.uv[c]), (&mut v, main.uv[c + 1])] {
                let rest: i32 = [right, below, below + 1].map(|i| i32::from(plane[i])).iter().sum();
                plane[at] = (4 * i32::from(average) - rest).clamp(0, 255) as u8;
            }
        }
    }
    Planes444 { y: main.y.clone(), u, v, width: main.width, height: main.height }
}
