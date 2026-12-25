//! The AVC444 colour split of MS-RDPEGFX 3.3.8.3.2 and 3.3.8.3.3 on the CPU: the main view
//! carries luma and subsampled chroma, the auxiliary view the chroma samples the main view drops.

#[cfg(test)]
mod reference;

use super::colour;
use super::hwmap;
use crate::stream::{ABGR8888, Rect, XBGR8888};
#[cfg(test)]
pub use reference::*;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Views are whole macroblocks: the auxiliary luma interleaves U and V rows per 16 lines.
pub(super) const MACROBLOCK: u32 = 16;
/// FreeRDP before 3.18 finds a v2 view's V half at the surface width rounded up to 16, halved;
/// later ones round it up to this.
const V2_WIDTH: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxLayout {
    /// AVC444 (3.3.8.3.2): the odd rows' U and V interleaved per macroblock row in its luma.
    V1,
    /// AVC444v2 (3.3.8.3.3): the odd columns in its luma, U left and V right, so every row
    /// keeps its place and a vertical scroll predicts from the last picture.
    V2,
}

impl AuxLayout {
    /// For views on two encoders: V2 where every client finds its V halves.
    pub fn of(target: (u32, u32)) -> AuxLayout {
        match view_size(target).0.is_multiple_of(V2_WIDTH) {
            true => AuxLayout::V2,
            false => AuxLayout::V1,
        }
    }
}

/// `fourcc` is one of the stream's four.
#[derive(Clone, Copy)]
pub struct Rgb<'a> {
    pub data: &'a [u8],
    pub stride: usize,
    pub size: (u32, u32),
    pub fourcc: u32,
}

pub struct PlaneMut<'a> {
    pub data: &'a mut [u8],
    pub stride: usize,
}

/// Of [`view_size`].
pub struct Nv12Mut<'a> {
    pub y: PlaneMut<'a>,
    pub uv: PlaneMut<'a>,
}

/// Fills `main` and `aux`, a V1 aux with main's bytes outside `read`. `before` is what the last
/// call with this `read` returned and all that changed since: untouched rows are left alone.
pub fn views(
    src: Rgb,
    main: Nv12Mut,
    aux: Nv12Mut,
    read: Rect,
    layout: AuxLayout,
    before: Option<(Flat, &[Rect])>,
) -> Flat {
    let helpers = |size| HELPERS.take(super::cpu_threads_for(size) - 1);
    views_in(src, [main, aux], read, layout, before, helpers, std::thread::Builder::new)
}

/// Shared by every screen's encoder.
static HELPERS: std::sync::LazyLock<Budget> =
    std::sync::LazyLock::new(|| Budget::new(super::cpu_threads() - 1));

struct Budget {
    total: usize,
    busy: AtomicUsize,
}

struct Taken<'a>(usize, &'a Budget);

impl Budget {
    fn new(total: usize) -> Budget {
        Budget { total, busy: AtomicUsize::new(0) }
    }

    /// Up to `want` of the threads no one else holds.
    fn take(&self, want: usize) -> Taken<'_> {
        let mut got = 0;
        let _ = (self.busy).try_update(Ordering::Relaxed, Ordering::Relaxed, |busy| {
            got = want.min(self.total.saturating_sub(busy));
            Some(busy + got)
        });
        Taken(got, self)
    }
}

impl Drop for Taken<'_> {
    fn drop(&mut self) {
        self.1.busy.fetch_sub(self.0, Ordering::Relaxed);
    }
}

/// [`views`] with the threads that `helpers` gives for the size converted. The caller converts
/// every band no thread built by `thread` picks up, so a failed spawn costs only time.
fn views_in<'a>(
    src: Rgb,
    [main, aux]: [Nv12Mut; 2],
    read: Rect,
    layout: AuxLayout,
    before: Option<(Flat, &[Rect])>,
    helpers: impl FnOnce((u32, u32)) -> Taken<'a>,
    thread: fn() -> std::thread::Builder,
) -> Flat {
    let (w, h) = view_size(src.size);
    let columns = w / MACROBLOCK;
    let (mut blocks, damage) = match before {
        Some((flat, damage)) => (flat.blocks, Some(damage)),
        None => (vec![true; (columns * (h / MACROBLOCK)) as usize], None),
    };
    if src.size.0 == 0 || src.size.1 == 0 {
        return Flat { columns, blocks };
    }
    let (w, h) = (w as usize, h as usize);
    for view in [&main, &aux] {
        for (p, rows) in [(&view.y, h), (&view.uv, h / 2)] {
            assert!(
                p.stride >= w && p.data.len() >= (rows - 1) * p.stride + w,
                "a view plane holds {rows} rows of {w} bytes"
            );
        }
    }
    let rows = MACROBLOCK as usize;
    let changed = |top: usize| {
        let touches =
            |r: &Rect| (r.y as usize) < top + rows && top < r.y.saturating_add(r.height) as usize;
        damage.is_none_or(|d| d.iter().any(touches))
    };
    fn band(plane: PlaneMut<'_>, rows: usize) -> impl Iterator<Item = PlaneMut<'_>> {
        let stride = plane.stride;
        (plane.data.chunks_mut(rows * stride)).map(move |data| PlaneMut { data, stride })
    }
    let parts: Vec<Band> = (band(main.y, rows).zip(band(main.uv, rows / 2)))
        .zip(band(aux.y, rows).zip(band(aux.uv, rows / 2)))
        .zip(blocks.chunks_mut(columns as usize))
        .enumerate()
        .map(|(i, (((my, muv), (ay, auv)), blocks))| Band {
            top: i * rows,
            main: Nv12Mut { y: my, uv: muv },
            aux: Nv12Mut { y: ay, uv: auv },
            blocks,
        })
        .filter(|b| changed(b.top))
        .collect();
    let taken = helpers((src.size.0, parts.len() as u32 * MACROBLOCK));
    let helpers = taken.0.min(parts.len().saturating_sub(1));
    let queue = Mutex::new(parts);
    let work = || {
        while let Some(b) = queue.lock().map_or(None, |mut q| q.pop()) {
            b.convert(src, read, layout, w);
        }
    };
    std::thread::scope(|s| {
        for _ in 0..helpers {
            if thread().spawn_scoped(s, work).is_err() {
                break;
            }
        }
        work();
    });
    Flat { columns, blocks }
}

/// The macroblock row of both views from `top` on, and its flat flags.
struct Band<'a> {
    top: usize,
    main: Nv12Mut<'a>,
    aux: Nv12Mut<'a>,
    blocks: &'a mut [bool],
}

impl Band<'_> {
    fn convert(self, src: Rgb, read: Rect, layout: AuxLayout, w: usize) {
        let Band { top, main, mut aux, blocks } = self;
        let mb = MACROBLOCK as usize;
        blocks.fill(true);
        let last = src.size.1 as usize - 1;
        let (mut u, mut v) = ([vec![0; w], vec![0; w]], [vec![0; w], vec![0; w]]);
        let average = |a: u8, b: u8, c: u8, d: u8| {
            ((u32::from(a) + u32::from(b) + u32::from(c) + u32::from(d) + 2) / 4) as u8
        };
        for r in (0..mb).step_by(2) {
            for i in 0..2 {
                let luma = &mut main.y.data[(r + i) * main.y.stride..][..w];
                yuv_row(src, (top + r + i).min(last), luma, &mut u[i], &mut v[i]);
            }
            let (u0, u1, v0, v1) = (&u[0], &u[1], &v[0], &v[1]);
            let main_uv = &mut main.uv.data[r / 2 * main.uv.stride..][..w];
            let aux_uv = &mut aux.uv.data[r / 2 * aux.uv.stride..][..w];
            for x in (0..w).step_by(2) {
                main_uv[x] = average(u0[x], u0[x + 1], u1[x], u1[x + 1]);
                main_uv[x + 1] = average(v0[x], v0[x + 1], v1[x], v1[x + 1]);
                if layout == AuxLayout::V1 {
                    aux_uv[x] = u0[x + 1];
                    aux_uv[x + 1] = v0[x + 1];
                }
                let same =
                    |p: &[u8], q: &[u8]| p[x] == p[x + 1] && p[x] == q[x] && q[x] == q[x + 1];
                if !(same(u0, u1) && same(v0, v1)) {
                    blocks[x / mb] = false;
                }
            }
            match layout {
                AuxLayout::V1 => {
                    // B4 and B5: the odd row's U and V.
                    for (row, plane) in [(r / 2, u1), (mb / 2 + r / 2, v1)] {
                        aux.y.data[row * aux.y.stride..][..w].copy_from_slice(plane);
                    }
                }
                AuxLayout::V2 => {
                    let (half, quarter) = (w / 2, w / 4);
                    for (i, (u, v)) in [(u0, v0), (u1, v1)].into_iter().enumerate() {
                        let luma = &mut aux.y.data[(r + i) * aux.y.stride..][..w];
                        for x in 0..half {
                            luma[x] = u[2 * x + 1];
                            luma[half + x] = v[2 * x + 1];
                        }
                    }
                    for (from, plane) in [(0, u1), (quarter, v1)] {
                        for x in 0..quarter {
                            aux_uv[2 * (from + x)] = plane[4 * x];
                            aux_uv[2 * (from + x) + 1] = plane[4 * x + 2];
                        }
                    }
                }
            }
        }
        if layout == AuxLayout::V2 {
            return;
        }
        let rows_in =
            |y: usize| (read.y as usize..read.y.saturating_add(read.height) as usize).contains(&y);
        let (left, right) = (read.x as usize, read.x.saturating_add(read.width) as usize);
        for r in 0..mb {
            let (lo, hi) = match rows_in(top + r) {
                true => (left.min(w), right.min(w)),
                false => (w, w),
            };
            keep_outside(&main.y, &mut aux.y, r, lo, hi, w);
        }
        for c in 0..mb / 2 {
            let (lo, hi) = match rows_in(top + 2 * c) {
                true => (left.next_multiple_of(2).min(w), right.next_multiple_of(2).min(w)),
                false => (w, w),
            };
            keep_outside(&main.uv, &mut aux.uv, c, lo, hi, w);
        }
    }
}

/// Row `r` of `aux` takes `main`'s bytes outside `lo..hi`.
fn keep_outside(main: &PlaneMut, aux: &mut PlaneMut, r: usize, lo: usize, hi: usize, w: usize) {
    let (m, a) = (&main.data[r * main.stride..][..w], &mut aux.data[r * aux.stride..][..w]);
    a[..lo].copy_from_slice(&m[..lo]);
    a[hi..].copy_from_slice(&m[hi..]);
}

/// The last pixel is repeated to the planes' width.
fn yuv_row(src: Rgb, row: usize, y: &mut [u8], u: &mut [u8], v: &mut [u8]) {
    let width = src.size.0 as usize;
    let rgb_first = matches!(src.fourcc, XBGR8888 | ABGR8888);
    let pixels = src.data[row * src.stride..][..width * 4].as_chunks::<4>().0;
    let planes = (y.iter_mut()).zip(u.iter_mut()).zip(v.iter_mut());
    for (&[a, g, c, _], ((y, u), v)) in pixels.iter().zip(planes) {
        let (r, b) = if rgb_first { (a, c) } else { (c, a) };
        [*y, *u, *v] = colour::yuv(r, g, b);
    }
    for p in [y, u, v] {
        let edge = p[width - 1];
        p[width..].fill(edge);
    }
}

/// Rounded up to whole macroblocks.
pub fn view_size((width, height): (u32, u32)) -> (u32, u32) {
    (width.next_multiple_of(MACROBLOCK), height.next_multiple_of(MACROBLOCK))
}

/// Per macroblock, whether each 2x2 block in it has one colour, so that the main view's chroma
/// alone is the picture's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Flat {
    pub columns: u32,
    pub blocks: Vec<bool>,
}

impl Flat {
    pub fn covers(&self, regions: &[Rect]) -> bool {
        let rows = self.blocks.len() as u32 / self.columns.max(1);
        regions.iter().all(|r| {
            let (x0, y0) = (r.x / MACROBLOCK, r.y / MACROBLOCK);
            let x1 = r.x.saturating_add(r.width).div_ceil(MACROBLOCK).min(self.columns);
            let y1 = r.y.saturating_add(r.height).div_ceil(MACROBLOCK).min(rows);
            (y0..y1).all(|y| (x0..x1).all(|x| self.blocks[(y * self.columns + x) as usize]))
        })
    }
}

/// The bounds of `regions` in whole macroblocks: what clients read of the auxiliary view.
pub fn read_rect(regions: &[Rect]) -> Rect {
    let x = regions.iter().map(|r| r.x).min().unwrap_or(0);
    let y = regions.iter().map(|r| r.y).min().unwrap_or(0);
    let right = regions.iter().map(|r| r.x + r.width).max().unwrap_or(0);
    let bottom = regions.iter().map(|r| r.y + r.height).max().unwrap_or(0);
    let x = x / MACROBLOCK * MACROBLOCK;
    let y = y / MACROBLOCK * MACROBLOCK;
    Rect {
        x,
        y,
        width: right.next_multiple_of(MACROBLOCK).saturating_sub(x),
        height: bottom.next_multiple_of(MACROBLOCK).saturating_sub(y),
    }
}

/// What the client updates from picture `n`: all of it on the IDR, else the damage in whole
/// blocks of `block` pixels, for AVC444 macroblocks, as clients pair aux rows from a region's top.
pub fn regions(size: (u32, u32), n: u32, damage: &[Rect], block: u32) -> Vec<Rect> {
    let (w, h) = hwmap::even(size);
    if n == 0 {
        return match w > 0 && h > 0 {
            true => vec![Rect::full((w, h))],
            false => Vec::new(),
        };
    }
    damage
        .iter()
        .filter_map(|r| {
            let (right, bottom) = (r.x.saturating_add(r.width), r.y.saturating_add(r.height));
            if r.x >= right.min(w) || r.y >= bottom.min(h) {
                return None;
            }
            let (x, y) = (r.x / block * block, r.y / block * block);
            let right = right.min(w).next_multiple_of(block).min(w);
            let bottom = bottom.min(h).next_multiple_of(block).min(h);
            Some(Rect { x, y, width: right - x, height: bottom - y })
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::stream::XRGB8888;

    /// xorshift64, so the pictures are the same on every run.
    pub(crate) struct Rng(pub(crate) u64);

    impl Rng {
        pub(crate) fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn byte(&mut self) -> u8 {
            self.next().to_le_bytes()[3]
        }

        pub(crate) fn rgb(&mut self, pixels: usize) -> Vec<[u8; 3]> {
            (0..pixels).map(|_| self.next().to_le_bytes()).map(|[r, g, b, ..]| [r, g, b]).collect()
        }

        pub(crate) fn plane(&mut self, len: usize) -> Vec<u8> {
            (0..len).map(|_| self.byte()).collect()
        }
    }

    pub(crate) fn crop(p: &Planes444, (width, height): (u32, u32)) -> Planes444 {
        let rows = |plane: &[u8]| -> Vec<u8> {
            (0..height as usize)
                .flat_map(|y| &plane[y * p.width as usize..][..width as usize])
                .copied()
                .collect()
        };
        Planes444 { y: rows(&p.y), u: rows(&p.u), v: rows(&p.v), width, height }
    }

    /// `back` is `src` except at even-row, even-column chroma samples, which come back from the
    /// rounded 2x2 average the main view carries and may be off by 2.
    fn assert_returns(back: &Planes444, src: &Planes444) {
        assert_eq!((back.width, back.height), (src.width, src.height));
        assert_eq!(back.y, src.y, "luma comes back exactly");
        for (name, b, s) in [("U", &back.u, &src.u), ("V", &back.v, &src.v)] {
            for y in 0..src.height {
                for x in 0..src.width {
                    let at = (y * src.width + x) as usize;
                    let off = b[at].abs_diff(s[at]);
                    let most = if x % 2 == 0 && y % 2 == 0 { 2 } else { 0 };
                    assert!(
                        off <= most,
                        "{name} at ({x}, {y}) is {} for {}, off by at most {most}",
                        b[at],
                        s[at]
                    );
                }
            }
        }
    }

    #[test]
    fn the_views_hold_the_cells_of_the_specification() {
        for size in [(32, 16), (13, 21)] {
            let (w, h) = size;
            let data = Rng(7).plane((w * h * 4) as usize);
            let src = Rgb { data: &data, stride: w as usize * 4, size, fourcc: XRGB8888 };
            let p = Planes444::from_rgb(src.data, src.stride, size, src.fourcc);
            // The last column and row repeat below and beside the picture.
            let at = |p: &[u8], x: u32, y: u32| p[(y.min(h - 1) * w + x.min(w - 1)) as usize];
            let (u, v) = (|x, y| at(&p.u, x, y), |x, y| at(&p.v, x, y));
            let average = |p: &[u8], x, y| {
                let block = [(x, y), (x + 1, y), (x, y + 1), (x + 1, y + 1)];
                ((block.iter().map(|&(x, y)| u32::from(at(p, x, y))).sum::<u32>() + 2) / 4) as u8
            };
            let view = view_size(size);
            let half = view.0 / 2;
            let (main, v1, _) = split(src, Rect::full(view), AuxLayout::V1);
            let (same, v2, _) = split(src, Rect::full(view), AuxLayout::V2);
            assert_eq!(main, same);
            // The sample at `x` of a plane's row `y`.
            type Sample<'a> = &'a dyn Fn(u32, u32) -> u8;
            let cells: [(&str, &[u8], Sample); 6] = [
                ("B1", &main.y, &|x, y| at(&p.y, x, y)),
                ("B2 and B3", &main.uv, &|x, y| match x % 2 {
                    0 => average(&p.u, x, 2 * y),
                    _ => average(&p.v, x - 1, 2 * y),
                }),
                ("v1 B4 and B5", &v1.y, &|x, y| match (y - y % 16, y % 16) {
                    (top, i @ 0..8) => u(x, top + 2 * i + 1),
                    (top, i) => v(x, top + 2 * (i - 8) + 1),
                }),
                ("v1 B6 and B7", &v1.uv, &|x, y| match x % 2 {
                    0 => u(x + 1, 2 * y),
                    _ => v(x, 2 * y),
                }),
                ("v2 B4 and B5", &v2.y, &|x, y| match x < half {
                    true => u(2 * x + 1, y),
                    false => v(2 * (x - half) + 1, y),
                }),
                ("v2 B6 to B9", &v2.uv, &|x, y| match x < half {
                    true => u(2 * x, 2 * y + 1),
                    false => v(2 * (x - half), 2 * y + 1),
                }),
            ];
            for (name, plane, sample) in cells {
                for (i, &got) in (0..).zip(plane) {
                    let (x, y) = (i % view.0, i / view.0);
                    assert_eq!(got, sample(x, y), "{name} at ({x}, {y}) of {size:?}");
                }
            }
        }
    }

    #[test]
    fn v2_goes_out_only_at_widths_whose_views_are_whole_32_columns() {
        for (width, layout) in [
            (1680, AuxLayout::V1),
            (1700, AuxLayout::V1),
            (1000, AuxLayout::V1),
            (1720, AuxLayout::V2),
            (1920, AuxLayout::V2),
            (1366, AuxLayout::V2),
        ] {
            assert_eq!(AuxLayout::of((width, 1050)), layout, "{width} px wide");
        }
    }

    #[test]
    fn from_rgb_converts_each_pixel_of_padded_rows_in_either_byte_order() {
        let (red, blue) = ([0, 0, 255, 0], [255, 0, 0, 0]);
        let data = [red, blue, [9; 4], red, red, [9; 4]].concat();
        let [ry, ru, rv] = colour::yuv(255, 0, 0);
        let [by, bu, bv] = colour::yuv(0, 0, 255);
        let p = Planes444::from_rgb(&data, 12, (2, 2), XRGB8888);
        assert_eq!(p.y, [ry, by, ry, ry]);
        assert_eq!(p.u, [ru, bu, ru, ru]);
        assert_eq!(p.v, [rv, bv, rv, rv]);
        let p = Planes444::from_rgb(&data, 12, (2, 2), ABGR8888);
        assert_eq!(p.y, [by, ry, by, by], "R, G, B, A in memory");
    }

    /// Luma and chroma with their strides.
    type Planes = [(Vec<u8>, usize); 2];

    /// Two views of `size` in planes whose rows are wider than them, filled with 0xAA.
    fn padded((w, h): (u32, u32)) -> [Planes; 2] {
        let (w, h) = (w as usize, h as usize);
        let view = [(w + 7, h), (w + 3, h / 2)];
        [view; 2].map(|v| v.map(|(stride, rows)| (vec![0xAA; stride * rows], stride)))
    }

    /// `before` as [`views`] has it, with what it returned already in `planes`.
    fn draw(
        src: Rgb,
        read: Rect,
        layout: AuxLayout,
        before: Option<(Flat, &[Rect])>,
        planes: &mut [Planes; 2],
        helpers: usize,
        thread: fn() -> std::thread::Builder,
    ) -> (Nv12, Nv12, Flat) {
        let budget = Budget::new(helpers);
        let out = planes.each_mut().map(|[y, uv]| Nv12Mut {
            y: PlaneMut { data: &mut y.0, stride: y.1 },
            uv: PlaneMut { data: &mut uv.0, stride: uv.1 },
        });
        let flat = views_in(src, out, read, layout, before, |_| budget.take(helpers), thread);
        let (width, height) = view_size(src.size);
        let [main, aux] = planes.each_ref().map(|[y, uv]| {
            let rows = |(data, stride): &(Vec<u8>, usize), n: u32| -> Vec<u8> {
                (0..n as usize)
                    .flat_map(|r| &data[r * stride..][..width as usize])
                    .copied()
                    .collect()
            };
            Nv12 { y: rows(y, height), uv: rows(uv, height / 2), width, height }
        });
        (main, aux, flat)
    }

    /// The views of a whole picture, drawn on the calling thread.
    pub(crate) fn split(src: Rgb, read: Rect, layout: AuxLayout) -> (Nv12, Nv12, Flat) {
        let mut planes = padded(view_size(src.size));
        draw(src, read, layout, None, &mut planes, 0, std::thread::Builder::new)
    }

    fn paint(data: &mut [u8], stride: usize, r: Rect, pixel: [u8; 4]) {
        for y in r.y..r.y + r.height {
            let row = &mut data[y as usize * stride + r.x as usize * 4..][..r.width as usize * 4];
            row.as_chunks_mut::<4>().0.fill(pixel);
        }
    }

    /// A client gets a random picture, greys on the left, back from its views. `helpers` threads
    /// draw it, and the one after it, as the calling thread does.
    fn check_bands(
        cases: &[((u32, u32), Rect)],
        layout: AuxLayout,
        helpers: &[usize],
        thread: fn() -> std::thread::Builder,
    ) {
        let mut rng = Rng(11);
        for &(size, read) in cases {
            let (w, h) = (size.0 as usize, size.1 as usize);
            let stride = w * 4 + 12;
            let mut data = rng.plane(stride * h);
            for row in data.chunks_exact_mut(stride) {
                for px in row[..w * 4].as_chunks_mut::<4>().0[..w / 2].iter_mut() {
                    *px = [px[0]; 4];
                }
            }
            // The last macroblock row turns grey and one pixel red.
            let bottom = (size.1 - 1) / MACROBLOCK * MACROBLOCK;
            let damage = [rect(0, bottom, size.0, size.1 - bottom), rect(0, size.1 / 2, 1, 1)];
            let mut next = data.clone();
            paint(&mut next, stride, damage[0], [90; 4]);
            paint(&mut next, stride, damage[1], [0, 0, 255, 0]);
            // Not in the damage: a row left alone still shows the picture before.
            let mut untold = next.clone();
            if size.1 / 2 >= MACROBLOCK {
                paint(&mut untold, stride, rect(0, 0, size.0, 1), [200; 4]);
            }
            for fourcc in [XRGB8888, ABGR8888] {
                let at = format!("{layout:?} {size:?} {fourcc:#x} read {read:?}");
                let src = |data| Rgb { data, stride, size, fourcc };
                let view = view_size(size);
                let (main, aux, flat) = split(src(&data), Rect::full(view), layout);
                let back = crop(&combine(layout, &main, &aux), size);
                assert_returns(&back, &Planes444::from_rgb(&data, stride, size, fourcc));

                let first = split(src(&data), read, layout);
                assert_eq!((&first.0, &first.2), (&main, &flat), "{at}");
                let right = read.x + read.width;
                for (y, x) in (0..view.1).flat_map(|y| (0..view.0).map(move |x| (y, x))) {
                    let kept = layout == AuxLayout::V1
                        && !((read.x..right).contains(&x)
                            && (read.y..read.y + read.height).contains(&y));
                    let want = if kept { &main } else { &aux };
                    let (luma, chroma) = ((y * view.0 + x) as usize, (y / 2 * view.0 + x) as usize);
                    assert_eq!(first.1.y[luma], want.y[luma], "luma at ({x}, {y}) of {at}");
                    assert_eq!(first.1.uv[chroma], want.uv[chroma], "chroma at ({x}, {y}) of {at}");
                }

                let second = split(src(&next), read, layout);
                for &n in helpers {
                    let mut planes = padded(view);
                    let mut draw = |data, before| {
                        draw(src(data), read, layout, before, &mut planes, n, thread)
                    };
                    assert_eq!(draw(&data, None), first, "{at} on {n} helpers");
                    let before = Some((flat.clone(), &damage[..]));
                    assert_eq!(draw(&untold, before), second, "after {at} on {n} helpers");
                }
            }
        }
    }

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect { x, y, width, height }
    }

    #[test]
    fn banded_views_equal_the_split_at_odd_sizes() {
        let cases = [
            ((13, 21), rect(0, 0, 16, 32)),
            ((33, 18), rect(16, 0, 16, 32)),
            ((100, 50), rect(16, 16, 48, 32)),
            ((250, 171), rect(32, 48, 96, 64)),
            ((64, 64), rect(0, 0, 0, 0)),
            ((1, 1), rect(0, 0, 16, 16)),
            ((33, 18), rect(32, 16, 32, 32)),
            ((250, 171), rect(240, 160, 32, 32)),
        ];
        check_bands(&cases, AuxLayout::V1, &[0, 1, 2, 3, 8], std::thread::Builder::new);
    }

    #[test]
    fn banded_v2_views_equal_the_split_at_odd_sizes() {
        let cases = [
            ((13, 21), rect(0, 0, 16, 32)),
            ((33, 18), rect(16, 0, 16, 32)),
            ((100, 50), rect(16, 16, 48, 32)),
            ((250, 171), rect(32, 48, 96, 64)),
            ((1, 1), rect(0, 0, 16, 16)),
        ];
        check_bands(&cases, AuxLayout::V2, &[0, 1, 3, 8], std::thread::Builder::new);
    }

    #[test]
    fn bands_whose_threads_fail_to_start_are_converted_by_the_caller() {
        // A stack larger than the address space: every spawn fails.
        let failing = || std::thread::Builder::new().stack_size(1 << 48);
        let case = [((250, 171), rect(32, 48, 96, 64))];
        check_bands(&case, AuxLayout::V1, &[1, 3], failing);
    }

    #[test]
    fn a_budget_hands_out_only_the_threads_no_one_holds() {
        let budget = Budget::new(3);
        let first = budget.take(5);
        assert_eq!(first.0, 3, "at most the budget");
        assert_eq!(budget.take(2).0, 0, "none while the first holds them all");
        drop(first);
        let again = budget.take(2);
        assert_eq!(again.0, 2, "returned on drop");
        assert_eq!(budget.take(2).0, 1, "the rest");
    }

    #[test]
    fn an_empty_picture_splits_into_empty_views() {
        let empty = Rgb { data: &[], stride: 0, size: (0, 0), fourcc: XRGB8888 };
        let (main, _, flat) = split(empty, Rect::full((0, 0)), AuxLayout::V1);
        assert_eq!((main.y.len(), flat.blocks.len()), (0, 0));
    }

    #[test]
    fn a_macroblock_is_flat_when_each_2x2_block_has_one_colour() {
        let flat = |size: (u32, u32), pixel: fn(u32, u32) -> [u8; 4]| {
            let data: Vec<u8> =
                (0..size.1).flat_map(|y| (0..size.0).flat_map(move |x| pixel(x, y))).collect();
            let src = Rgb { data: &data, stride: size.0 as usize * 4, size, fourcc: XRGB8888 };
            split(src, Rect::full(size), AuxLayout::V1).2
        };
        // Greys anywhere; red in a 2x2-aligned block of macroblock (0, 0), and a red column
        // at x 17 that splits blocks of macroblock (1, 0).
        let picture = flat((40, 20), |x, y| match (x, y) {
            (4..6, 2..4) | (17, _) => [0, 0, 255, 0],
            _ => [(x * 6) as u8; 4],
        });
        assert_eq!(picture.columns, 3);
        assert_eq!(picture.blocks, [true, false, true, true, false, true]);
        assert!(picture.covers(&[rect(0, 0, 16, 32)]));
        assert!(picture.covers(&[rect(32, 0, 16, 32), rect(0, 16, 16, 16)]));
        assert!(!picture.covers(&[rect(0, 0, 16, 16), rect(16, 16, 2, 2)]));
        let edge = flat((33, 18), |x, _| if x == 32 { [0, 0, 255, 0] } else { [9; 4] });
        assert_eq!(
            edge.blocks, [true; 6],
            "the padding repeats the last column, so its blocks are flat"
        );
    }

    #[test]
    fn regions_are_whole_macroblocks_inside_the_even_picture() {
        let rect = |x, y, width, height| Rect { x, y, width, height };
        assert_eq!(
            regions((101, 51), 0, &[], MACROBLOCK),
            [rect(0, 0, 100, 50)],
            "the IDR: the whole even picture"
        );
        assert_eq!(
            regions((101, 51), 3, &[rect(17, 20, 1, 1), rect(90, 40, 11, 11)], MACROBLOCK),
            [rect(16, 16, 16, 16), rect(80, 32, 20, 18)]
        );
        assert_eq!(regions((101, 51), 3, &[rect(100, 0, 1, 51)], MACROBLOCK), []);
        assert_eq!(read_rect(&[rect(18, 3, 4, 2), rect(20, 20, 10, 4)]), rect(16, 0, 16, 32));
        assert_eq!(
            regions(
                (64, 64),
                1,
                &[rect(u32::MAX - 1, 0, 2, 2), rect(8, 8, u32::MAX, 1)],
                MACROBLOCK
            ),
            [rect(0, 0, 64, 16)],
            "edges past u32 saturate"
        );
    }
}
