//! The keyboard layout cell.

use crate::raster::Canvas;
use crate::text::{Align, TextRenderer};
use crate::theme::ColorScheme;

pub fn draw_layout(
    text: &TextRenderer,
    cs: &ColorScheme,
    label: &str,
    px: i32,
    size_px: u32,
) -> Canvas {
    let px = px.max(8);
    let mut c = Canvas::new(px as u32, px as u32);
    let r = c.bounds();
    c.fill_rect(r, cs.hilight);
    text.draw(&mut c, r, label, false, cs.hilight_text, Align::Center, size_px);
    c
}
