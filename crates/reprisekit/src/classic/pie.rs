//! The capacity pie in flat colours, drawn by [`crate::pieart`].

use crate::pieart::Palette;
use crate::theme::Color;

pub const PALETTE: Palette = Palette {
    used: Color::rgb(0x00, 0x00, 0xFF),
    free: Color::rgb(0xFF, 0x00, 0xFF),
    used_side: Color::rgb(0x00, 0x00, 0x80),
    free_side: Color::rgb(0x80, 0x00, 0x80),
    edge: Color::rgb(0x00, 0x00, 0x00),
    gloss: false,
};
