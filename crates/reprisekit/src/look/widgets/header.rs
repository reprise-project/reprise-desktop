//! A list header. Rects are device px, already scaled by `p.s`.

use crate::look::Paint;
use crate::look::styled;
use crate::pointer::Interaction;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::style::Part;
use crate::theme::Color;

/// Rows of 1, 3, 5 and 7 px.
const ARROW_W: i32 = 7;
const ARROW_H: i32 = 4;

/// Design px.
const MARK_W: i32 = 2;
const CLASSIC_GHOST: f32 = 0.5;
const STYLED_GHOST: f32 = 0.6;

pub fn draw_strip(c: &mut Canvas, p: &Paint, r: Rect) {
    if let Some(st) = p.look.style()
        && styled::header::draw_strip(st, c, p, r)
    {
        return;
    }
    c.fill_rect(r, p.cs.button_face);
    c.edge_t(r, EdgeStyle::ButtonRaised, p.cs, p.s);
}

/// `sorted` when the column carries the sort arrow. Returns the rect its title goes in, which the
/// caller insets by its own text margin.
pub fn draw_item(c: &mut Canvas, p: &Paint, r: Rect, ptr: Interaction, sorted: bool) -> Rect {
    if let Some(st) = p.look.style()
        && let Some(t) = styled::header::draw_item(st, c, p, r, ptr, sorted)
    {
        return t;
    }
    c.fill_rect(r, p.cs.button_face);
    if ptr == Interaction::Pressed {
        let s = p.s;
        for side in [
            Rect::new(r.x, r.y, r.width, s),
            Rect::new(r.x, r.bottom() - s, r.width, s),
            Rect::new(r.x, r.y, s, r.height),
            Rect::new(r.right() - s, r.y, s, r.height),
        ] {
            c.fill_rect(side, p.cs.button_shadow);
        }
    } else {
        c.edge_t(r, EdgeStyle::ButtonRaised, p.cs, p.s);
    }
    classic_title_rect(p, r, ptr)
}

pub fn title_ink(p: &Paint, ptr: Interaction) -> Color {
    p.look
        .style()
        .and_then(|st| styled::button::held_ink(st, Part::HeaderItem, ptr))
        .unwrap_or(p.cs.button_text)
}

/// The rect [`draw_item`] returns, without drawing.
pub fn item_title_rect(p: &Paint, r: Rect, ptr: Interaction, sorted: bool) -> Rect {
    p.look
        .style()
        .and_then(|st| styled::header::title_rect(st, p, r, ptr, sorted))
        .unwrap_or_else(|| classic_title_rect(p, r, ptr))
}

fn classic_title_rect(p: &Paint, r: Rect, ptr: Interaction) -> Rect {
    match ptr {
        Interaction::Pressed => Rect::new(r.x + p.s, r.y + p.s, r.width, r.height),
        _ => r,
    }
}

/// A column's button in a dialog's list (the tray's Customize list), flatter than [`draw_item`]'s
/// in Classic. Returns the rect its title goes in.
pub fn draw_thin_item(c: &mut Canvas, p: &Paint, r: Rect, ptr: Interaction) -> Rect {
    if let Some(st) = p.look.style()
        && let Some(t) = styled::header::draw_item(st, c, p, r, ptr, false)
    {
        return t;
    }
    c.fill_rect(r, p.cs.button_face);
    c.edge_t(r, EdgeStyle::ThinRaised, p.cs, p.s);
    r
}

pub fn sort_arrow_width(p: &Paint) -> i32 {
    p.look
        .style()
        .and_then(styled::header::sort_arrow_width)
        .unwrap_or(ARROW_W)
}

pub fn draw_sort_arrow(
    c: &mut Canvas,
    p: &Paint,
    x: i32,
    header: Rect,
    asc: bool,
    ptr: Interaction,
) {
    if let Some(st) = p.look.style()
        && styled::header::draw_sort_arrow(st, c, p, x, header, asc, ptr)
    {
        return;
    }
    let s = p.s;
    let y = header.y + ((header.height / s - ARROW_H) / 2).max(0) * s;
    for row in 0..ARROW_H {
        let w = 1 + 2 * row;
        let inset = (ARROW_H - 1 - row) * s;
        let ry = if asc { row } else { ARROW_H - 1 - row };
        c.fill_rect(
            Rect::new(x + inset, y + ry * s, w * s, s),
            p.cs.button_shadow,
        );
    }
}

/// The opacity of a moving title's ghost.
pub fn ghost_level(p: &Paint) -> f32 {
    match p.look.style() {
        Some(_) => STYLED_GHOST,
        None => CLASSIC_GHOST,
    }
}

/// A moving title's drop mark, centred on the column edge at `x`.
pub fn draw_move_mark(c: &mut Canvas, p: &Paint, x: i32, header: Rect) {
    let ink = match p.look.style() {
        Some(_) => p.cs.hilight,
        None => p.cs.window_text,
    };
    let w = MARK_W * p.s;
    if header.width < w {
        return;
    }
    // An edge scrolled just out of the strip still shows its mark at the strip's end.
    let left = (x - w / 2).clamp(header.x, header.right() - w);
    c.fill_rect(Rect::new(left, header.y, w, header.height), ink);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;

    /// A design pixel off at most beside the title; over the title it keeps to the header's top.
    #[test]
    fn the_sort_arrow_is_centred_down_a_header_grown_with_the_text() {
        for interface in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let mut tops = Vec::new();
            for pct in [100, 200] {
                for s in [1, 2] {
                    let theme = theme_for(interface).with_text_size(pct).scaled(s);
                    let p = theme.paint();
                    let h = theme.controls().list_header * s;
                    let header = Rect::new(0, 0, 60 * s, h);
                    for asc in [true, false] {
                        let mut c = Canvas::new(header.width as u32, h as u32);
                        draw_sort_arrow(&mut c, &p, 10 * s, header, asc, Interaction::Idle);
                        let inked: Vec<i32> = (0..h)
                            .filter(|&y| (0..header.width).any(|x| c.get(x, y) >> 24 != 0))
                            .collect();
                        let at = format!("{interface:?} at {pct}% scale {s}, rising {asc}");
                        let (top, bottom) = (inked[0], h - 1 - inked[inked.len() - 1]);
                        match p.look.controls_at_100().header_arrow_over {
                            true => tops.push((s, asc, top)),
                            false => assert!(
                                (top - bottom).abs() <= s,
                                "{at}: {top} px over, {bottom} under"
                            ),
                        }
                    }
                }
            }
            let (at_100, at_200) = tops.split_at(tops.len() / 2);
            assert_eq!(
                at_100, at_200,
                "{interface:?}: over the title, the same rows at 200%"
            );
        }
    }
}
