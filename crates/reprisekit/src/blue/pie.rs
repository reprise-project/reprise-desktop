use super::Tone;
use crate::pieart::Palette;
use crate::theme::Color;

const FREE: Color = Color::rgb(0xE0, 0x48, 0xE0);
const BLACK: Color = Color::rgb(0, 0, 0);
/// How far toward black a share's band and the outline go.
const SIDE_SHADE: u8 = 96;
const EDGE_SHADE: u8 = 160;

pub(super) fn palette(v: Tone) -> Palette {
    let used = v.scheme().system.hilight;
    Palette {
        used,
        free: FREE,
        used_side: used.toward(BLACK, SIDE_SHADE),
        free_side: FREE.toward(BLACK, SIDE_SHADE),
        edge: used.toward(BLACK, EDGE_SHADE),
        gloss: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pie_pins_in_each_scheme_at_scale_1_and_2() {
        let mut got = Vec::new();
        for v in Tone::ALL {
            let all = crate::pieart::tests::pie_pins(&palette(v), &format!("{v:?}"));
            // The one pin of each twin's highlight.
            let shown = if Tone::PINNED.contains(&v) { all.len() } else { usize::from(v.dark) };
            got.extend(all.into_iter().take(shown));
        }
        crate::pins::check("blue/pie", &got);
    }
}
