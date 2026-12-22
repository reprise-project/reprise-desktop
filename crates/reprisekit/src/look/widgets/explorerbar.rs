//! The forwarders an explorer bar paints through: the style's `ExplorerBarHeader` and
//! `ExplorerBarClose` parts when it has them, Classic's drawing otherwise.

use crate::art::glyph::{Glyph, draw_glyph_strokes, mark_px};
use crate::look::Paint;
use crate::look::styled;
use crate::pointer::Interaction;
use crate::raster::{Canvas, EdgeStyle, Rect};

pub fn draw_strip(c: &mut Canvas, p: &Paint, bar: Rect, header: Rect) {
    if let Some(st) = p.look.style()
        && styled::explorerbar::draw_strip(st, c, header, p.s)
    {
        return;
    }
    let Paint { cs, s, .. } = *p;
    c.fill_rect(header, cs.button_face);
    c.etched_frame_t(bar, cs, s);
    let (x, y, w) = (bar.x, header.bottom(), bar.width);
    c.fill_rect(Rect::new(x + 2 * s, y, w - 3 * s, s), cs.button_shadow);
    c.fill_rect(Rect::new(x + s, y + s, w - 3 * s, s), cs.button_hilight);
}

/// The close box in `r`, 16x14 px in Classic at 100% text, its mark centred and grown by
/// [`mark_px`]; a style's part fills `r`.
pub fn draw_close(c: &mut Canvas, p: &Paint, r: Rect, ptr: Interaction) {
    if let Some(st) = p.look.style()
        && styled::explorerbar::draw_close(st, c, r, ptr, p.s)
    {
        return;
    }
    let Paint { cs, s, .. } = *p;
    if ptr != Interaction::Idle {
        c.edge_t(r, EdgeStyle::ThinRaised, cs, s);
    }
    let q = mark_px(r.height, 14, s);
    let (x, y) = (r.x + (r.width - 16 * q) / 2, r.y + (r.height - 14 * q) / 2);
    draw_glyph_strokes(c, x, y, q, Glyph::Close, cs.button_text, cs.button_face);
}
