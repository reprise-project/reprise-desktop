//! An account picture picker: the stock pictures in a grid, the picked picture beside it and
//! Browse... under that. User Accounts' Picture tab and Welcome's picture page lay it out; the
//! host decodes a browsed file and saves the pick.

use crate::art::userpic::{self, ALL, Picture};
use crate::controls::form::{Control, Form, Item};
use crate::controls::iconlist::{self, Flow, IconList};
use crate::raster::{Canvas, Rect};
use crate::theme::TextUnits;

pub const STOCK: &str = "stock";
pub const PREVIEW: &str = "preview";
pub const BROWSE: &str = "browse";

pub const PREVIEW_PX: u32 = 96;
const STOCK_PX: u32 = 48;
const STOCK_COLS: i32 = 4;
/// Between the grid and the picked picture.
const GAP: i32 = 24;

/// The stock pictures at the grid's size grown by `u`.
pub fn stock_icons(u: TextUnits) -> Vec<Option<Canvas>> {
    let px = u.px(STOCK_PX);
    ALL.iter().map(|p| Some(userpic::draw(*p, px))).collect()
}

fn grid_size() -> (i32, i32) {
    let side = STOCK_PX as i32 + 2 * iconlist::GRID_PAD;
    let rows = ALL.len().div_ceil(STOCK_COLS as usize) as i32;
    (STOCK_COLS * side + 4, rows * side + 4)
}

/// The width the picker takes at 100% text.
pub fn width() -> i32 {
    grid_size().0 + GAP + PREVIEW_PX as i32 + 4
}

/// The grid at (`x`, `y`) with its stock pictures grown by `u`, `face` (at [`PREVIEW_PX`] grown
/// by `u`) beside it and Browse... under that.
pub fn items(x: i32, y: i32, face: Canvas, u: TextUnits) -> Vec<Item> {
    let names = ALL.iter().map(|p| p.name()).collect();
    let (list_w, list_h) = grid_size();
    let px = PREVIEW_PX as i32 + 4;
    let right = x + list_w + GAP;
    vec![
        Item::new(
            STOCK,
            Rect::new(x, y, list_w, list_h),
            Control::IconList(Box::new(IconList {
                flow: Flow::Grid {
                    icon: STOCK_PX as i32,
                },
                ..IconList::new(names, stock_icons(u), None)
            })),
        )
        .grows(),
        Item::new(
            PREVIEW,
            Rect::new(right, y, px, px),
            Control::Picture {
                canvas: Some(face),
                frame: 2,
                sharp: None,
            },
        )
        .grows(),
        Item::button_at(
            BROWSE,
            right,
            y + px + 12,
            px,
            &tr!("userpicture-browse"),
            true,
        ),
    ]
}

/// The stock picture picked in `form`'s grid.
pub fn picked(form: &Form) -> Option<Picture> {
    match form.item(STOCK).map(|i| &i.control) {
        Some(Control::IconList(l)) => l.selected.and_then(|i| ALL.get(i).copied()),
        _ => None,
    }
}

/// Pick `p` in the grid, or none for a browsed file; a keyed grid's keys move to the pick.
pub fn select(form: &mut Form, p: Option<Picture>) {
    if let Some(Control::IconList(l)) = form.item_mut(STOCK).map(|i| &mut i.control) {
        l.selected = p.and_then(|p| ALL.iter().position(|q| *q == p));
        if l.keyed.is_some() && l.selected.is_some() {
            l.keyed = l.selected;
        }
    }
}

/// Draw the grid's stock pictures again grown by `u`.
pub fn regrow(form: &mut Form, u: TextUnits) {
    if let Some(Control::IconList(l)) = form.item_mut(STOCK).map(|i| &mut i.control) {
        l.icons = stock_icons(u);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_picks_a_stock_picture_and_none_lets_it_go() {
        let face = userpic::silhouette(PREVIEW_PX);
        let mut f = Form::new(items(16, 80, face, TextUnits::ONE));
        select(&mut f, Some(ALL[3]));
        assert_eq!(picked(&f), Some(ALL[3]));
        select(&mut f, None);
        assert_eq!(picked(&f), None);
    }
}
