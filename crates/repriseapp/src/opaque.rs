//! A window's opaque region: the tiles of its buffer whose every pixel is opaque, rechecked where
//! a frame drew, so the compositor skips drawing what lies beneath them.

/// Buffer pixels on a tile's side.
const TILE: i32 = 32;

/// Past this many rects the window claims no opaque region: the compositor only skips less.
const MAX_RECTS: usize = 64;

/// A rect `(x, y, width, height)`.
pub(crate) type Px = (i32, i32, i32, i32);

#[derive(Debug, Default)]
pub(crate) struct Opaque {
    /// The buffer size the tiles cover.
    buffer: (i32, i32),
    /// Row-major, a tile per [`TILE`] buffer pixels, the last row and column cut short.
    tiles: Vec<bool>,
    /// The region last given to the surface, surface-local; None before the first.
    set: Option<Vec<Px>>,
}

impl Opaque {
    /// Recheck the tiles that `drawn` (buffer pixels) reaches in `pixels` (premultiplied ARGB,
    /// `buffer.0` wide); a new buffer size checks every tile.
    pub(crate) fn update(&mut self, pixels: &[u32], buffer: (i32, i32), drawn: &[Px]) {
        let (cols, rows) = tiles_of(buffer);
        let all = [(0, 0, buffer.0, buffer.1)];
        let drawn = match self.buffer == buffer {
            true => drawn,
            false => {
                self.buffer = buffer;
                self.tiles = vec![false; (cols * rows) as usize];
                &all
            }
        };
        for &(x, y, w, h) in drawn {
            let c0 = x.max(0) / TILE;
            let r0 = y.max(0) / TILE;
            let c1 = ((x + w).min(buffer.0) + TILE - 1) / TILE;
            let r1 = ((y + h).min(buffer.1) + TILE - 1) / TILE;
            for r in r0..r1.min(rows) {
                for c in c0..c1.min(cols) {
                    self.tiles[(r * cols + c) as usize] = opaque_tile(pixels, buffer, c, r);
                }
            }
        }
    }

    /// The [`region`](Opaque::region) for a surface `size` when it differs from the one last
    /// given to the surface, now taken as given.
    pub(crate) fn changed(&mut self, size: (i32, i32)) -> Option<&[Px]> {
        let region = self.region(size);
        if self.set.as_ref() == Some(&region) {
            return None;
        }
        Some(self.set.insert(region))
    }

    /// The opaque tiles as surface-local rects for a surface `size` showing the whole buffer,
    /// rounded in; none when they take more than [`MAX_RECTS`] rects.
    fn region(&self, size: (i32, i32)) -> Vec<Px> {
        let (cols, rows) = tiles_of(self.buffer);
        let (bw, bh) = self.buffer;
        if bw <= 0 || bh <= 0 {
            return Vec::new();
        }
        // Runs of opaque tiles per row, a run continuing one above with the same columns.
        let mut open: Vec<(i32, i32, i32)> = Vec::new();
        let mut rects = Vec::new();
        let mut close = |c0: i32, c1: i32, r0: i32, r1: i32| {
            let x0 = div_up(c0 * TILE * size.0, bw);
            let x1 = ((c1 * TILE).min(bw) * size.0) / bw;
            let y0 = div_up(r0 * TILE * size.1, bh);
            let y1 = ((r1 * TILE).min(bh) * size.1) / bh;
            if x1 > x0 && y1 > y0 {
                rects.push((x0, y0, x1 - x0, y1 - y0));
            }
        };
        for r in 0..=rows {
            let mut runs = Vec::new();
            let mut c = 0;
            while r < rows && c < cols {
                if !self.tiles[(r * cols + c) as usize] {
                    c += 1;
                    continue;
                }
                let start = c;
                while c < cols && self.tiles[(r * cols + c) as usize] {
                    c += 1;
                }
                runs.push((start, c));
            }
            let mut next = Vec::new();
            for (c0, c1, r0) in open.drain(..) {
                match runs.iter().position(|&run| run == (c0, c1)) {
                    Some(k) => {
                        runs.swap_remove(k);
                        next.push((c0, c1, r0));
                    }
                    None => close(c0, c1, r0, r),
                }
            }
            next.extend(runs.into_iter().map(|(c0, c1)| (c0, c1, r)));
            open = next;
        }
        if rects.len() > MAX_RECTS {
            rects.clear();
        }
        rects
    }
}

fn tiles_of((w, h): (i32, i32)) -> (i32, i32) {
    ((w.max(0) + TILE - 1) / TILE, (h.max(0) + TILE - 1) / TILE)
}

fn div_up(a: i32, b: i32) -> i32 {
    (a + b - 1) / b
}

fn opaque_tile(pixels: &[u32], (bw, bh): (i32, i32), c: i32, r: i32) -> bool {
    let (x0, y0) = (c * TILE, r * TILE);
    let (x1, y1) = ((x0 + TILE).min(bw), (y0 + TILE).min(bh));
    (y0..y1).all(|y| {
        let row = (y * bw) as usize;
        pixels
            .get(row + x0 as usize..row + x1 as usize)
            .is_some_and(|px| px.iter().fold(u32::MAX, |a, &p| a & p) >> 24 == 0xff)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buffer(w: i32, h: i32, clear: Px) -> Vec<u32> {
        let mut px = vec![0xff20_4060; (w * h) as usize];
        let (cx, cy, cw, ch) = clear;
        for y in cy..cy + ch {
            for x in cx..cx + cw {
                px[(y * w + x) as usize] = 0x8010_2030;
            }
        }
        px
    }

    #[test]
    fn a_translucent_pixel_leaves_its_tile_out_and_the_rest_is_opaque() {
        let px = buffer(96, 64, (40, 10, 1, 1));
        let mut o = Opaque::default();
        o.update(&px, (96, 64), &[]);
        assert_eq!(
            o.region((96, 64)),
            vec![(0, 0, 32, 32), (64, 0, 32, 32), (0, 32, 96, 32)],
            "the tile at 32,0 holds the translucent pixel"
        );
    }

    #[test]
    fn at_a_scale_the_region_rounds_into_the_surface() {
        let px = buffer(100, 64, (0, 0, 0, 0));
        let mut o = Opaque::default();
        o.update(&px, (100, 64), &[]);
        assert_eq!(o.region((50, 32)), vec![(0, 0, 50, 32)], "scale 2");
        let px = buffer(96, 64, (0, 0, 1, 64));
        o.update(&px, (96, 64), &[]);
        assert_eq!(
            o.region((64, 43)),
            vec![(22, 0, 42, 43)],
            "a buffer shown at 1.5: the tile from 32 starts at 21.3, so at 22"
        );
    }

    #[test]
    fn a_frame_rechecks_only_the_tiles_it_drew() {
        let mut px = buffer(64, 64, (0, 0, 0, 0));
        let mut o = Opaque::default();
        o.update(&px, (64, 64), &[]);
        px[0] = 0;
        px[40 * 64 + 40] = 0;
        o.update(&px, (64, 64), &[(36, 36, 8, 8)]);
        assert_eq!(
            o.region((64, 64)),
            vec![(0, 0, 64, 32), (0, 32, 32, 32)],
            "the clear pixel at 0,0 lies outside what the frame drew"
        );
        let px = buffer(32, 64, (0, 0, 0, 0));
        o.update(&px, (32, 64), &[]);
        assert_eq!(
            o.region((32, 64)),
            vec![(0, 0, 32, 64)],
            "a new buffer size rechecks every tile"
        );
    }

    #[test]
    fn the_region_is_given_again_only_when_it_changes() {
        let mut px = buffer(64, 32, (0, 0, 0, 0));
        let mut o = Opaque::default();
        o.update(&px, (64, 32), &[]);
        assert_eq!(o.changed((64, 32)), Some(&[(0, 0, 64, 32)][..]));
        o.update(&px, (64, 32), &[(0, 0, 64, 32)]);
        assert_eq!(o.changed((64, 32)), None, "the same tiles");
        px[40] = 0;
        o.update(&px, (64, 32), &[(40, 0, 1, 1)]);
        assert_eq!(o.changed((64, 32)), Some(&[(0, 0, 32, 32)][..]));
        assert_eq!(
            o.changed((32, 16)),
            Some(&[(0, 0, 16, 16)][..]),
            "a new size"
        );
    }

    #[test]
    fn past_max_rects_the_window_claims_no_region() {
        let (w, h) = (TILE * 18, TILE * 8);
        let mut px = vec![0xff00_0000; (w * h) as usize];
        for r in 0..8 {
            for c in (r % 2..18).step_by(2) {
                px[((r * TILE) * w + c * TILE) as usize] = 0;
            }
        }
        let mut o = Opaque::default();
        o.update(&px, (w, h), &[]);
        assert!(o.region((w, h)).is_empty(), "a checkerboard of 72 tiles");
        px.fill(0xff00_0000);
        o.update(&px, (w, h), &[(0, 0, w, h)]);
        assert_eq!(o.region((w, h)), vec![(0, 0, w, h)]);
    }
}
