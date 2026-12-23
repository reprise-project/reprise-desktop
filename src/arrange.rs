//! Window arrangement for the taskbar menu: Cascade, Tile Horizontally and
//! Tile Vertically. Pure geometry; the compositor un-maximizes the windows
//! and applies the frame rects these return, top row first.

use crate::raster::Rect;

/// What the taskbar menu's Undo row puts back: the last Cascade or Tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Undo {
    Cascade,
    Tile,
}

/// Cascade `count` windows across `usable`: each the same size, three
/// quarters of the area at most, offset from the last by `step` down and
/// right, with no slot past the area's bottom-right corner. `step` is the
/// caption height (`cascade_step`). Windows never shrink below a third of
/// the area: a long list first tightens the step, then, at one pixel a step,
/// wraps back to the corner.
pub fn cascade(count: usize, usable: Rect, step: i32) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let n = count as i32;
    let step = step.max(1);
    // The spread leaves at least a third of the area for the windows.
    let max_spread_x = (usable.width * 2 / 3).max(0);
    let max_spread_y = (usable.height * 2 / 3).max(0);
    let slots = n.min(max_spread_x.min(max_spread_y) + 1);
    let gaps = (slots - 1).max(1);
    let step_x = step.min(max_spread_x / gaps);
    let step_y = step.min(max_spread_y / gaps);
    let size = |len: i32, step: i32| (len - step * (slots - 1)).min(len * 3 / 4).max(1);
    let (w, h) = (size(usable.width, step_x), size(usable.height, step_y));
    (0..n)
        .map(|i| {
            let k = i % slots;
            Rect::new(usable.x + k * step_x, usable.y + k * step_y, w, h)
        })
        .collect()
}

/// The narrowest and the lowest tile before a second row or column opens: a
/// window drawn wider than its tile runs under the next one, its caption
/// buttons with it.
const TILE_MIN: (i32, i32) = (500, 200);

/// Tile `count` windows in horizontal bands, each the full width and a
/// share of the height ("Tile Windows Horizontally"), in as many columns as
/// keep the bands [`TILE_MIN`] high.
pub fn tile_horizontal(count: usize, usable: Rect) -> Vec<Rect> {
    let (cols, rows) = most_tiles(usable);
    let columns = parts(count, count.div_ceil(rows).min(cols));
    lines(&columns, usable.width)
        .flat_map(|((x, w), windows)| {
            strips(windows, usable.height).map(move |(y, h)| (x, y, w, h))
        })
        .map(|(x, y, w, h)| Rect::new(usable.x + x, usable.y + y, w, h))
        .collect()
}

/// Tile `count` windows in vertical columns, each the full height and a
/// share of the width ("Tile Windows Vertically"), in as many rows as keep
/// the columns [`TILE_MIN`] wide, but two columns at least.
pub fn tile_vertical(count: usize, usable: Rect) -> Vec<Rect> {
    let (cols, _) = most_tiles(usable);
    let rows = parts(count, count.div_ceil(cols.max(2)));
    lines(&rows, usable.height)
        .flat_map(|((y, h), windows)| strips(windows, usable.width).map(move |(x, w)| (x, y, w, h)))
        .map(|(x, y, w, h)| Rect::new(usable.x + x, usable.y + y, w, h))
        .collect()
}

/// How many tiles of [`TILE_MIN`] fit beside and above each other.
fn most_tiles(usable: Rect) -> (usize, usize) {
    let most = |len: i32, least: i32| (len / least).max(1) as usize;
    (
        most(usable.width, TILE_MIN.0),
        most(usable.height, TILE_MIN.1),
    )
}

/// `count` windows shared out over `lines` rows or columns, the first ones
/// taking the odd windows.
fn parts(count: usize, lines: usize) -> Vec<usize> {
    (0..lines)
        .map(|i| count / lines + usize::from(i < count % lines))
        .collect()
}

/// Each row or column of `windows` with its strip of `total`.
fn lines(windows: &[usize], total: i32) -> impl Iterator<Item = ((i32, i32), usize)> {
    strips(windows.len(), total).zip(windows.iter().copied())
}

/// `total` cut into `count` equal strips, each its start and length. The last
/// one takes any remainder, so the strips meet the far edge exactly. A strip
/// is at least one pixel, so a list longer than that wraps back to the first.
fn strips(count: usize, total: i32) -> impl Iterator<Item = (i32, i32)> {
    let count = count as i32;
    let slots = count.clamp(1, total.max(1));
    let base = total / slots;
    (0..count).map(move |i| {
        let k = i % slots;
        let start = k * base;
        let len = if k == slots - 1 { total - start } else { base };
        (start, len.max(1))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cascade_steps_from_the_corner_at_three_quarters_of_the_area() {
        let u = Rect::new(0, 0, 800, 600);
        let at = |k| Rect::new(k, k, 600, 450);
        assert_eq!(cascade(3, u, 24), [at(0), at(24), at(48)]);
    }

    #[test]
    fn a_longer_cascade_narrows_to_end_at_the_bottom_right() {
        let u = Rect::new(0, 0, 800, 600);
        let r = cascade(12, u, 24);
        assert_eq!((r[0].width, r[0].height), (536, 336));
        assert_eq!((r[11].right(), r[11].bottom()), (800, 600));
    }

    #[test]
    fn cascade_stops_spreading_for_a_long_list() {
        let u = Rect::new(0, 0, 300, 300);
        let r = cascade(50, u, 24);
        // Never below a third of the area.
        assert!(r[0].width >= 100, "{}", r[0].width);
        assert!(r.last().unwrap().right() <= u.right());
    }

    #[test]
    fn cascade_wraps_when_the_list_outnumbers_the_pixels() {
        let u = Rect::new(10, 20, 30, 30);
        let r = cascade(100, u, 24);
        assert_eq!(r.len(), 100);
        assert!(
            r.iter().all(|w| w.width >= 10 && w.height >= 10),
            "every window at least 10x10"
        );
        assert!(
            r.iter()
                .all(|w| w.right() <= u.right() && w.bottom() <= u.bottom()),
            "every window ends inside (40, 50)"
        );
    }

    #[test]
    fn tiles_stay_inside_when_the_list_outnumbers_the_pixels() {
        let u = Rect::new(10, 20, 50, 40);
        for r in [tile_horizontal(100, u), tile_vertical(100, u)] {
            assert_eq!(r.len(), 100);
            assert!(
                r.iter().all(|w| w.x >= u.x && w.y >= u.y),
                "every tile starts at or after (10, 20)"
            );
            assert!(
                r.iter()
                    .all(|w| w.right() <= u.right() && w.bottom() <= u.bottom()),
                "every tile ends at or before (60, 60)"
            );
        }
    }

    #[test]
    fn horizontal_tiles_stack_full_width() {
        let u = Rect::new(10, 20, 800, 600);
        let r = tile_horizontal(3, u);
        assert!(r.iter().all(|w| w.x == 10 && w.width == 800));
        assert_eq!(r[0].y, 20);
        assert_eq!(r[1].y, 20 + 200);
        assert_eq!(r[2].bottom(), u.bottom());
    }

    #[test]
    fn vertical_tiles_sit_side_by_side_full_height() {
        let u = Rect::new(0, 0, 1500, 900);
        let r = tile_vertical(3, u);
        assert!(r.iter().all(|w| w.y == 0 && w.height == 900));
        assert_eq!(r[0].x, 0);
        assert_eq!(r[1].x, 500);
        assert_eq!(r[2].right(), u.right());
    }

    #[test]
    fn a_long_list_tiles_in_rows_and_columns_no_narrower_than_the_least_tile() {
        let u = Rect::new(0, 0, 1920, 1050);
        let sizes = |r: &[Rect]| r.iter().map(|w| (w.width, w.height)).collect::<Vec<_>>();
        let r = tile_vertical(11, u);
        assert_eq!(sizes(&r[..9]), [(640, 262); 9]);
        assert_eq!(sizes(&r[9..]), [(960, 264); 2], "the last row's two");
        assert_eq!((r[3].x, r[3].y), (0, 262), "row by row");
        let r = tile_horizontal(11, u);
        assert_eq!(sizes(&r[..3]), [(640, 262); 3]);
        assert_eq!(sizes(&r[8..]), [(640, 350); 3], "the last column's three");
        assert_eq!((r[4].x, r[4].y), (640, 0), "column by column");
        let narrow = Rect::new(0, 0, 1280, 760);
        for r in [tile_vertical(20, narrow), tile_horizontal(20, narrow)] {
            assert_eq!(sizes(&r), [(640, 76); 20], "two columns of ten");
        }
    }

    #[test]
    fn vertical_tiles_sit_side_by_side_where_two_of_the_least_do_not_fit() {
        for (width, height) in [(960, 510), (910, 480)] {
            let half = width / 2;
            let u = Rect::new(0, 0, width, height);
            let side = |x, y, h| Rect::new(x, y, half, h);
            assert_eq!(
                tile_vertical(2, u),
                [side(0, 0, height), side(half, 0, height)]
            );
            let low = height / 2;
            assert_eq!(
                tile_vertical(4, u),
                [
                    side(0, 0, low),
                    side(half, 0, low),
                    side(0, low, low),
                    side(half, low, low)
                ]
            );
        }
    }

    #[test]
    fn one_window_fills_the_area() {
        let u = Rect::new(5, 5, 400, 300);
        assert_eq!(tile_horizontal(1, u), vec![u]);
        assert_eq!(tile_vertical(1, u), vec![u]);
    }

    #[test]
    fn no_windows_gives_nothing() {
        let u = Rect::new(0, 0, 100, 100);
        assert!(cascade(0, u, 24).is_empty());
        assert!(tile_horizontal(0, u).is_empty());
    }
}
