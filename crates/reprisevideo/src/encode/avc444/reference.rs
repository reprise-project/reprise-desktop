//! The split and what a client makes of it, sample by sample as the specification has them, for the
//! tests of the ways that run.

use super::super::colour;
use super::{AuxLayout, Flat, MACROBLOCK, view_size};
use crate::stream::{ABGR8888, Rect, XBGR8888};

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

/// The padding to [`view_size`] repeats the last column and row.
pub fn split_v1(src: &Planes444) -> (Nv12, Nv12) {
    let (main, [u, v]) = main_view(src);
    let (w, h) = (main.width as usize, main.height as usize);
    let mut aux_uv = Vec::with_capacity(w * h / 2);
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            aux_uv.extend([u[y * w + x + 1], v[y * w + x + 1]]);
        }
    }
    let mut aux_y = Vec::with_capacity(w * h);
    for row in 0..h {
        let (is_v, from) = aux_luma_source(row);
        let plane = if is_v { &v } else { &u };
        aux_y.extend_from_slice(&plane[from * w..][..w]);
    }
    let aux = Nv12 { y: aux_y, uv: aux_uv, width: main.width, height: main.height };
    (main, aux)
}

/// [`split_v1`] in the v2 layout: luma halves of the odd columns' U and V (B4, B5), chroma
/// quarters of the odd rows' U and V at columns 4x and 4x + 2 (B6 to B9).
pub fn split_v2(src: &Planes444) -> (Nv12, Nv12) {
    let (main, [u, v]) = main_view(src);
    let (w, h) = (main.width as usize, main.height as usize);
    let mut aux_y = Vec::with_capacity(w * h);
    for row in 0..h {
        for p in [&u, &v] {
            aux_y.extend((0..w / 2).map(|x| p[row * w + 2 * x + 1]));
        }
    }
    let mut aux_uv = Vec::with_capacity(w * h / 2);
    for row in (1..h).step_by(2) {
        for p in [&u, &v] {
            let line = &p[row * w..][..w];
            aux_uv.extend(line.as_chunks::<4>().0.iter().flat_map(|c| [c[0], c[2]]));
        }
    }
    let aux = Nv12 { y: aux_y, uv: aux_uv, width: main.width, height: main.height };
    (main, aux)
}

/// The main view of `src` at its view size, and its padded U and V planes.
fn main_view(src: &Planes444) -> (Nv12, [Vec<u8>; 2]) {
    let (w, h) = view_size((src.width, src.height));
    let (y, u, v) = (pad(&src.y, src, w, h), pad(&src.u, src, w, h), pad(&src.v, src, w, h));
    let (width, height) = (w, h);
    let (w, h) = (w as usize, h as usize);
    let at = |x: usize, y: usize| y * w + x;
    let average = |p: &[u8], x, y| {
        let sum = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)]
            .map(|i| u32::from(p[i]))
            .iter()
            .sum::<u32>();
        ((sum + 2) / 4) as u8
    };
    let mut uv = Vec::with_capacity(w * h / 2);
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            uv.extend([average(&u, x, y), average(&v, x, y)]);
        }
    }
    let main = Nv12 { y, uv, width, height };
    (main, [u, v])
}

/// The last column and row are repeated; black for an empty `src`.
fn pad(plane: &[u8], src: &Planes444, w: u32, h: u32) -> Vec<u8> {
    let (sw, sh) = (src.width as usize, src.height as usize);
    if sw == 0 || sh == 0 {
        return vec![0; (w * h) as usize];
    }
    let mut out = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        let line = &plane[y.min(sh - 1) * sw..][..sw];
        out.extend_from_slice(line);
        out.resize(out.len() + w as usize - sw, line[sw - 1]);
    }
    out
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

/// `aux` showing `main`'s picture outside `read` (whole macroblocks), which clients never read
/// there: a view predicted from the other then codes only what changed.
pub fn keep_main_outside(main: &Nv12, aux: &mut Nv12, read: Rect) {
    let w = main.width as usize;
    let inside = |x: u32, y: u32| {
        x >= read.x && x < read.x + read.width && y >= read.y && y < read.y + read.height
    };
    for y in 0..main.height {
        for x in 0..main.width {
            if !inside(x, y) {
                let at = y as usize * w + x as usize;
                aux.y[at] = main.y[at];
            }
        }
    }
    for y in (0..main.height).step_by(2) {
        for x in (0..main.width).step_by(2) {
            if !inside(x, y) {
                let at = y as usize / 2 * w + x as usize;
                aux.uv[at..at + 2].copy_from_slice(&main.uv[at..at + 2]);
            }
        }
    }
}

impl Flat {
    /// The last column and row are repeated to the view size.
    pub fn of(src: &Planes444) -> Flat {
        let (w, h) = view_size((src.width, src.height));
        let (columns, rows) = (w / MACROBLOCK, h / MACROBLOCK);
        let at = |x: u32, y: u32| {
            let (x, y) = (x.min(src.width.max(1) - 1), y.min(src.height.max(1) - 1));
            (y * src.width + x) as usize
        };
        let chroma = |x, y| src.u.get(at(x, y)).zip(src.v.get(at(x, y)));
        let block_flat = |x, y| {
            let c = chroma(x, y);
            [(x + 1, y), (x, y + 1), (x + 1, y + 1)].iter().all(|&(x, y)| chroma(x, y) == c)
        };
        let mut blocks = Vec::with_capacity((columns * rows) as usize);
        for my in 0..rows {
            for mx in 0..columns {
                let (x0, y0) = (mx * MACROBLOCK, my * MACROBLOCK);
                blocks.push(
                    (y0..y0 + MACROBLOCK)
                        .step_by(2)
                        .all(|y| (x0..x0 + MACROBLOCK).step_by(2).all(|x| block_flat(x, y))),
                );
            }
        }
        Flat { columns, blocks }
    }
}
