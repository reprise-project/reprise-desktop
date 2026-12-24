//! The item boxes and expanders of list, tree and icon views.

use crate::look::Paint;
use crate::look::styled;
use crate::raster::{Canvas, Rect};
use crate::theme::Color;

pub use crate::look::styled::item::Mark;

/// A box spans the row or cell; Classic's highlight only the label.
pub fn boxed(p: &Paint) -> bool {
    p.look.style().is_some_and(styled::item::boxes_items)
}

/// Dimmed text (a row's detail) on a selected item box.
pub fn dimmed_on_selection(p: &Paint) -> Color {
    (p.look.style())
        .and_then(|st| st.dimmed_on_selection)
        .unwrap_or(p.cs.gray_text)
}

/// True when the look boxes its items, whether or not `m` draws anything. A selection greys with
/// `m.dim` or in an inactive window; `r` is device px.
pub fn draw_item(c: &mut Canvas, p: &Paint, r: Rect, m: Mark) -> bool {
    let m = Mark {
        dim: m.dim || !p.active,
        ..m
    };
    p.look
        .style()
        .is_some_and(|st| styled::item::draw_item(st, c, r, m, p.s))
}

/// `p` for a list or tree, which a look that boxes its items draws without the focus (`!focused`)
/// as in an inactive window.
pub fn pane<'a>(p: &Paint<'a>, focused: bool) -> Paint<'a> {
    Paint {
        active: p.active && (focused || !boxed(p)),
        ..*p
    }
}

pub fn boxes_desktop(p: &Paint) -> bool {
    p.look
        .style()
        .is_some_and(|st| st.part(crate::style::Part::DesktopItem).is_some())
}

/// False, drawing nothing, in a look without one.
pub fn draw_desktop_item(c: &mut Canvas, p: &Paint, r: Rect, m: Mark) -> bool {
    p.look
        .style()
        .is_some_and(|st| styled::item::draw_desktop_item(st, c, r, m, p.s))
}

/// A selected desktop label's fill.
/// [`Style::desktop_label_edge`](crate::style::Style::desktop_label_edge) darkens its 1 px edge, so
/// the box shows on a wallpaper of the fill's own colour.
pub fn fill_desktop_label(c: &mut Canvas, p: &Paint, r: Rect, fill: Color) {
    match p.look.style().and_then(|st| st.desktop_label_edge) {
        Some(darken) => {
            c.fill_rect(r, fill.toward(Color::rgb(0, 0, 0), darken));
            c.fill_rect(r.inset(p.s), fill);
        }
        None => c.fill_rect(r, fill),
    }
}

pub fn has_expanders(p: &Paint) -> bool {
    p.look
        .style()
        .is_some_and(|st| st.part(crate::style::Part::TreeExpander).is_some())
}

/// Centred on device point `at`; false in a look without one, which keeps Classic's box.
pub fn draw_expander(c: &mut Canvas, p: &Paint, at: (i32, i32), expanded: bool, hot: bool) -> bool {
    let look = p.small_look(c);
    let p = &p.small(&look);
    p.look
        .style()
        .is_some_and(|st| styled::item::draw_expander(st, c, at, expanded, hot, p.s))
}

/// `g` is the device px per box px of Classic's 9 px box.
pub fn draw_expander_or_box(c: &mut Canvas, p: &Paint, at: (i32, i32), expanded: bool, g: i32) {
    if !draw_expander(c, p, at, expanded, false) {
        crate::classic::widgets::draw_tree_box(c, p.cs, at, g, expanded);
    }
}
