//! The forwarders list, tree and icon views mark their items through: the style's item
//! box ([`crate::style::Part::ListItem`]) when it has one, else Classic's highlight.

use crate::look::Paint;
use crate::look::styled;
use crate::raster::{Canvas, Rect};
use crate::theme::Color;

pub use crate::look::styled::item::Mark;

/// Whether `p`'s look boxes its items: a box spans the row or cell, Classic's highlight only the label.
pub fn boxed(p: &Paint) -> bool {
    p.look.style().is_some_and(styled::item::boxes_items)
}

/// Dimmed text (a row's detail) drawn on a selected item box: the style's
/// [`dimmed_on_selection`](crate::style::Style::dimmed_on_selection), else `gray_text`.
pub fn dimmed_on_selection(p: &Paint) -> Color {
    (p.look.style())
        .and_then(|st| st.dimmed_on_selection)
        .unwrap_or(p.cs.gray_text)
}

/// `m`'s box across `r` (device px); true when the look boxes its items, whether or not `m`
/// draws anything. A selection greys with `m.dim` when the window is inactive (`p.active`).
pub fn draw_item(c: &mut Canvas, p: &Paint, r: Rect, m: Mark) -> bool {
    let m = Mark {
        dim: m.dim || !p.active,
        ..m
    };
    p.look
        .style()
        .is_some_and(|st| styled::item::draw_item(st, c, r, m, p.s))
}

/// `p` for a list or tree whose window may be active but which lacks the focus (`!focused`): a
/// look that boxes its items draws it as in an inactive window, its selection grey and a tree's
/// expanders shown only under the pointer.
pub fn pane<'a>(p: &Paint<'a>, focused: bool) -> Paint<'a> {
    Paint {
        active: p.active && (focused || !boxed(p)),
        ..*p
    }
}

/// Whether `p`'s look draws its own desktop box ([`draw_desktop_item`]).
pub fn boxes_desktop(p: &Paint) -> bool {
    p.look
        .style()
        .is_some_and(|st| st.part(crate::style::Part::DesktopItem).is_some())
}

/// A desktop icon's box for `m` across `r` ([`styled::item::draw_desktop_item`]); false under
/// a look without one.
pub fn draw_desktop_item(c: &mut Canvas, p: &Paint, r: Rect, m: Mark) -> bool {
    p.look
        .style()
        .is_some_and(|st| styled::item::draw_desktop_item(st, c, r, m, p.s))
}

/// A selected desktop label's `fill` across `r`, inside a 1 px darker edge under a look with
/// [`Style::desktop_label_edge`](crate::style::Style::desktop_label_edge), so the box holds
/// its shape on a wallpaper of the fill's own colour.
pub fn fill_desktop_label(c: &mut Canvas, p: &Paint, r: Rect, fill: Color) {
    match p.look.style().and_then(|st| st.desktop_label_edge) {
        Some(darken) => {
            c.fill_rect(r, fill.toward(Color::rgb(0, 0, 0), darken));
            c.fill_rect(r.inset(p.s), fill);
        }
        None => c.fill_rect(r, fill),
    }
}

/// Whether `p`'s look draws its own tree expanders ([`draw_expander`]) in place of Classic's
/// plus and minus boxes.
pub fn has_expanders(p: &Paint) -> bool {
    p.look
        .style()
        .is_some_and(|st| st.part(crate::style::Part::TreeExpander).is_some())
}

/// A tree expander centred on device point `at`, grown with the text ([`Paint::small`]); false
/// under a look without one, which keeps Classic's box.
pub fn draw_expander(c: &mut Canvas, p: &Paint, at: (i32, i32), expanded: bool, hot: bool) -> bool {
    let look = p.small_look(c);
    let p = &p.small(&look);
    p.look
        .style()
        .is_some_and(|st| styled::item::draw_expander(st, c, at, expanded, hot, p.s))
}

/// [`draw_expander`], or Classic's 9 px box at `g` device px per box px under a look without one.
pub fn draw_expander_or_box(c: &mut Canvas, p: &Paint, at: (i32, i32), expanded: bool, g: i32) {
    if !draw_expander(c, p, at, expanded, false) {
        crate::classic::widgets::draw_tree_box(c, p.cs, at, g, expanded);
    }
}
