//! Which thumbnails a host fetches and keeps: those of the cells on and near the view.

use super::{Entry, Layout, ShellView};
use crate::raster::Rect;

/// How many view sizes past the edge a cell's thumbnail is fetched ahead and kept.
pub const NEAR_SCREENS: i32 = 1;

/// The bytes of thumbnails a view holds before [`trim_thumbs`] drops the far ones.
pub const THUMB_BUDGET: usize = 64 << 20;

/// How far `c` lies outside `body` along each axis, 0 on an axis where they overlap.
fn off_view(body: Rect, c: Rect) -> (i32, i32) {
    let dx = (body.x - c.right()).max(c.x - body.right()).max(0);
    let dy = (body.y - c.bottom()).max(c.y - body.bottom()).max(0);
    (dx, dy)
}

/// Distance past the view of each cell within [`NEAR_SCREENS`] of it, by entry.
fn near(lay: &Layout) -> impl Iterator<Item = (usize, i32)> + '_ {
    let b = lay.body;
    let (w, h) = (NEAR_SCREENS * b.width, NEAR_SCREENS * b.height);
    (lay.cells.iter().enumerate()).filter_map(move |(i, &c)| {
        let (dx, dy) = off_view(b, c);
        (dx <= w && dy <= h).then_some((i, dx + dy))
    })
}

/// The entries within [`NEAR_SCREENS`] of the view: those on it first, then the nearer.
pub fn near_view(lay: &Layout) -> Vec<usize> {
    let mut near: Vec<(i32, usize)> = near(lay).map(|(i, d)| (d, i)).collect();
    near.sort_unstable();
    near.into_iter().map(|(_, i)| i).collect()
}

/// The bytes of `e`'s thumbnail and its tile's picture.
fn picture_bytes(e: &Entry) -> usize {
    ([&e.thumb, &e.tile].into_iter().flatten())
        .map(|t| std::mem::size_of_val(t.pixels.as_slice()))
        .sum()
}

pub fn thumb_bytes(sv: &ShellView) -> usize {
    sv.entries.iter().map(picture_bytes).sum()
}

/// Drops the pictures of the entries farthest from the view, past [`NEAR_SCREENS`], until the rest
/// hold at most [`THUMB_BUDGET`] bytes. The focused entry keeps its own. True when one went.
pub fn trim_thumbs(sv: &mut ShellView, lay: &Layout) -> bool {
    let mut held = thumb_bytes(sv);
    if held <= THUMB_BUDGET {
        return false;
    }
    let mut kept = vec![false; sv.entries.len()];
    for (i, _) in near(lay) {
        if let Some(k) = kept.get_mut(i) {
            *k = true;
        }
    }
    if let Some(k) = sv.selection.focus.and_then(|f| kept.get_mut(f)) {
        *k = true;
    }
    let b = lay.body;
    let mut far: Vec<(i32, usize)> = (sv.entries.iter().enumerate())
        .filter(|&(i, e)| picture_bytes(e) > 0 && !kept[i])
        .map(|(i, _)| match lay.cells.get(i) {
            Some(&c) => (off_view(b, c).0 + off_view(b, c).1, i),
            None => (i32::MAX, i),
        })
        .collect();
    far.sort_unstable_by(|a, b| b.cmp(a));
    let mut dropped = false;
    for (_, i) in far {
        if held <= THUMB_BUDGET {
            break;
        }
        let e = &mut sv.entries[i];
        held -= picture_bytes(e);
        (e.thumb, e.tile) = (None, None);
        dropped = true;
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::metrics::ControlMetrics;
    use crate::controls::shellview::{Mode, layout};
    use crate::raster::Canvas;

    fn view(n: usize) -> ShellView {
        let mut sv = ShellView { mode: Mode::Thumbnails, ..Default::default() };
        sv.set_entries(
            (0..n)
                .map(|i| Entry { id: i as u64, name: format!("{i}.png"), ..Default::default() })
                .collect(),
        );
        sv
    }

    fn lay(sv: &ShellView) -> Layout {
        layout(sv, Rect::new(0, 0, 600, 400), &ControlMetrics::CLASSIC)
    }

    #[test]
    fn near_view_lists_the_cells_on_the_view_first_and_stops_a_screen_past_it() {
        let mut sv = view(2000);
        sv.top = 4000;
        let l = lay(&sv);
        let near = near_view(&l);
        let on: Vec<usize> =
            (0..sv.entries.len()).filter(|&i| !l.cells[i].intersect(&l.body).is_empty()).collect();
        assert!(!on.is_empty());
        assert_eq!(near[..on.len()], on[..], "the cells on the view lead");
        assert!(near.len() < 4 * on.len(), "{} near for {} on", near.len(), on.len());
        assert!(near.iter().all(|&i| {
            let c = l.cells[i];
            c.bottom() >= l.body.y - l.body.height && c.y <= l.body.bottom() + l.body.height
        }));
    }

    #[test]
    fn trim_thumbs_drops_the_farthest_until_under_the_budget_and_keeps_the_near_and_focus() {
        let mut sv = view(2000);
        for (i, e) in sv.entries.iter_mut().enumerate() {
            let picture = Some(Canvas::new(94, 94).into());
            match i % 2 {
                0 => e.thumb = picture,
                _ => e.tile = picture,
            }
        }
        sv.selection.focus = Some(1000);
        let l = lay(&sv);
        assert!(thumb_bytes(&sv) > THUMB_BUDGET);

        assert!(trim_thumbs(&mut sv, &l));
        assert!(thumb_bytes(&sv) <= THUMB_BUDGET);
        assert!(sv.entries[1000].thumb.is_some(), "the focused entry keeps its own");
        assert!(near_view(&l).iter().all(|&i| picture_bytes(&sv.entries[i]) > 0));
        assert!(sv.entries[1998].thumb.is_none(), "the last entries are the farthest");
        assert!(sv.entries[1999].tile.is_none(), "a tile goes as a thumbnail does");
        assert!(!trim_thumbs(&mut sv, &l), "nothing more goes under the budget");
    }
}
