//! Which thumbnails a host fetches and keeps: those of the cells on and near the view.

use super::{Layout, ShellView};
use crate::raster::Rect;

/// How many view heights (and widths) past the view's edge a cell counts as near: its
/// thumbnail is fetched ahead of a scroll and kept past [`THUMB_BUDGET`].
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

/// The bytes `sv`'s thumbnails hold.
pub fn thumb_bytes(sv: &ShellView) -> usize {
    (sv.entries.iter())
        .filter_map(|e| e.thumb.as_ref())
        .map(|t| std::mem::size_of_val(t.pixels.as_slice()))
        .sum()
}

/// Drops the thumbnails of entries past [`NEAR_SCREENS`] of the view, farthest first, until
/// those left hold at most [`THUMB_BUDGET`] bytes. The focused entry keeps its own. True when
/// one went.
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
        .filter(|&(i, e)| e.thumb.is_some() && !kept[i])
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
        if let Some(t) = sv.entries[i].thumb.take() {
            held -= std::mem::size_of_val(t.pixels.as_slice());
            dropped = true;
        }
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::metrics::ControlMetrics;
    use crate::controls::shellview::{Entry, Mode, layout};
    use crate::raster::Canvas;

    fn view(n: usize) -> ShellView {
        let mut sv = ShellView {
            mode: Mode::Thumbnails,
            ..Default::default()
        };
        sv.set_entries(
            (0..n)
                .map(|i| Entry {
                    id: i as u64,
                    name: format!("{i}.png"),
                    ..Default::default()
                })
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
        let on: Vec<usize> = (0..sv.entries.len())
            .filter(|&i| !l.cells[i].intersect(&l.body).is_empty())
            .collect();
        assert!(!on.is_empty());
        assert_eq!(near[..on.len()], on[..], "the cells on the view lead");
        assert!(
            near.len() < 4 * on.len(),
            "{} near for {} on",
            near.len(),
            on.len()
        );
        assert!(near.iter().all(|&i| {
            let c = l.cells[i];
            c.bottom() >= l.body.y - l.body.height && c.y <= l.body.bottom() + l.body.height
        }));
    }

    #[test]
    fn trim_thumbs_drops_the_farthest_until_under_the_budget_and_keeps_the_near_and_focus() {
        let mut sv = view(2000);
        for e in &mut sv.entries {
            e.thumb = Some(Canvas::new(94, 94).into());
        }
        sv.selection.focus = Some(1000);
        let l = lay(&sv);
        assert!(thumb_bytes(&sv) > THUMB_BUDGET);

        assert!(trim_thumbs(&mut sv, &l));
        assert!(thumb_bytes(&sv) <= THUMB_BUDGET);
        assert!(
            sv.entries[1000].thumb.is_some(),
            "the focused entry keeps its own"
        );
        assert!(near_view(&l).iter().all(|&i| sv.entries[i].thumb.is_some()));
        assert!(
            sv.entries[1999].thumb.is_none(),
            "the last entry is the farthest"
        );
        assert!(
            !trim_thumbs(&mut sv, &l),
            "nothing more goes under the budget"
        );
    }
}
