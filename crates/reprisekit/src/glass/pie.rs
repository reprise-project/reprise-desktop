//! The capacity pie: a glossy blue used share over a pale violet free one, outlined dark on a
//! light sheet and light on a dark one.

use super::Mode;
use crate::pieart::Palette;
use crate::theme::Color;

pub(super) fn palette(mode: Mode) -> Palette {
    Palette {
        used: Color::rgb(0x2A, 0x7F, 0xD8),
        free: Color::rgb(0xC9, 0x9A, 0xE0),
        used_side: Color::rgb(0x18, 0x4F, 0x92),
        free_side: Color::rgb(0x86, 0x5C, 0x9E),
        edge: match mode {
            Mode::Light => Color::rgb(0x4A, 0x5A, 0x72),
            Mode::Dark => Color::rgb(0xA8, 0xB4, 0xC8),
        },
        gloss: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pie_pins_at_scale_1_and_2() {
        let got: Vec<_> = (Mode::ALL.into_iter())
            .flat_map(|m| crate::pieart::tests::pie_pins(&palette(m), &format!("Glass {m:?}")))
            .collect();
        crate::pins::check("glass/pie", &got);
    }
}
