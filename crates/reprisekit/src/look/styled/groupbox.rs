//! The group box through [`Part::GroupBox`], its top line broken behind the label where the style's
//! [`GroupLabel`] puts it.

use crate::classic::widgets::draw_label;
use crate::look::Paint;
use crate::look::styled::disabled_ink;
use crate::raster::{Canvas, Rect};
use crate::style::{GroupLabel, Part, State, Style};
use crate::text::{Align, TextRenderer, split_mnemonic};

#[expect(clippy::too_many_arguments)]
pub fn draw_group_box(
    st: &Style,
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    g: Rect,
    label_r: Rect,
    label: &str,
    enabled: bool,
    px: u32,
) -> bool {
    if st.part(Part::GroupBox).is_none() {
        return false;
    }
    let s = p.s;
    st.draw(c, g, Part::GroupBox, State::Normal, p.s);
    // The break shows what sits behind the box: the dialog face or the page's own pixels.
    let GroupLabel { nudge: (dx, dy), before, after, rows } = st.group_label;
    let label_r = Rect::new(label_r.x + dx * s, label_r.y + dy * s, label_r.width, label_r.height);
    let drawn = text.measure(&split_mnemonic(label).0, false, px);
    if drawn == 0 {
        return true;
    }
    let gap = Rect::new(label_r.x - before * s, g.y, drawn + (before + after) * s, rows * s);
    p.fill_back(c, gap);
    let (text, ink) = match enabled {
        true => (text, crate::look::widgets::group_label_ink(p)),
        false => (text.inked(), disabled_ink(st, Part::GroupBox, p)),
    };
    draw_label(c, text, label_r, label, false, ink, Align::Left, px, s);
    true
}

#[cfg(test)]
mod tests {
    use crate::blue::Variant;
    use crate::classic;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::look::widgets::draw_group_box;
    use crate::raster::{Canvas, Rect};
    use crate::text::TextRenderer;

    #[test]
    fn a_classic_look_paints_the_classic_painter() {
        let theme = theme_for(Interface::Classic);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let g = Rect::new(2, 20, 150, 50);
        let label_r = Rect::new(10, 15, 50, 13);
        let (mut a, mut b) = (Canvas::new(160, 80), Canvas::new(160, 80));
        draw_group_box(&mut a, &text, &theme.paint(), g, label_r, "&Group", true, px);
        classic::widgets::draw_group_box(
            &mut b,
            &text,
            &theme.paint(),
            g,
            label_r,
            "&Group",
            true,
            px,
        );
        assert!(a == b, "a Classic look paints the Classic painter");
    }

    fn line(v: Variant) -> u32 {
        v.scheme().group_box.rim.argb()
    }

    /// An access key's "&" doesn't widen the break.
    #[test]
    fn a_blue_group_box_breaks_its_line_3_px_before_and_2_px_past_the_label() {
        let theme = theme_for(Interface::Blue);
        let text = TextRenderer::load(&theme.fonts);
        crate::pins::fonts();
        let px = theme.fonts.size_px;
        let cs = &theme.colors;
        let (face, border, ink) = (
            cs.button_face.argb(),
            line(Variant::Blue),
            Variant::Blue.scheme().inks.group_label.argb(),
        );
        for (g, plain, keyed) in [
            (Rect::new(161, 52, 104, 40), "Direction", "&Direction"),
            (Rect::new(24, 241, 357, 72), "Screen saver", "&Screen saver"),
        ] {
            let drawn = text.measure(plain, false, px);
            let label_r = Rect::new(g.x + 10, g.y - 5, drawn, 13);
            let draw = |label: &str| {
                let mut c = Canvas::new(400, 330);
                c.fill_rect(c.bounds(), cs.button_face);
                draw_group_box(&mut c, &text, &theme.paint(), g, label_r, label, true, px);
                c
            };
            let (a, b) = (draw(plain), draw(keyed));
            for c in [&a, &b] {
                let x = label_r.x;
                assert_eq!(c.get(x - 4, g.y), border, "{keyed}: line before");
                for dx in [-3, -2, -1] {
                    assert_eq!(c.get(x + dx, g.y), face, "{keyed}: gap at {dx}");
                }
                let ink_at = |x: i32| (label_r.y..label_r.bottom()).any(|y| c.get(x, y) == ink);
                assert!(ink_at(x), "{keyed}: the label's ink starts on its x");
                assert!(ink_at(x + drawn - 2), "{keyed}: the last ink column");
                for dx in [drawn - 1, drawn] {
                    assert!(!ink_at(x + dx), "{keyed}: no ink at {dx}");
                    assert_eq!(c.get(x + dx, g.y), face, "{keyed}: gap at {dx}");
                }
                assert_eq!(c.get(x + drawn + 1, g.y), border, "{keyed}: line after");
            }
            let row = |c: &Canvas| (g.x..g.right()).map(|x| c.get(x, g.y)).collect::<Vec<_>>();
            assert_eq!(row(&a), row(&b), "{keyed} breaks the line as {plain} does");
        }
    }

    /// Row 241 is still in the page's fade.
    #[test]
    fn a_blue_group_box_on_a_page_breaks_its_line_to_the_page() {
        let theme = theme_for(Interface::Blue);
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let p = theme.paint();
        let page = Rect::new(9, 49, 386, 495);
        let g = Rect::new(24, 241, 357, 72);
        let drawn = text.measure("Screen saver", false, px);
        let label_r = Rect::new(g.x + 10, g.y - 5, drawn, 13);
        let mut bare = Canvas::new(400, 560);
        bare.fill_rect(bare.bounds(), theme.colors.button_face);
        crate::look::widgets::draw_page(&mut bare, &p, page);
        let mut c = bare.clone();
        draw_group_box(&mut c, &text, &p.on_page(page), g, label_r, "&Screen saver", true, px);
        let x = label_r.x;
        for dx in [-3, -2, -1, drawn] {
            assert_eq!(c.get(x + dx, g.y), 0xFFF7_F7F3, "the page's row at gap {dx}");
            assert_eq!(c.get(x + dx, g.y), bare.get(x + dx, g.y), "gap {dx} is the page");
        }
        assert_eq!(c.get(x - 4, g.y), line(Variant::Blue), "the line runs up to the gap");
    }

    /// Drawn on a scale-2 canvas, and at paint scale 2 on a scale-1 canvas.
    #[test]
    fn a_blue_group_box_at_scale_2_is_painted_for_scale_2() {
        let mut theme = theme_for(Interface::Blue);
        let text = TextRenderer::load(&theme.fonts);
        let (g, label_r) = (Rect::new(2, 20, 150, 50), Rect::new(10, 15, 50, 13));
        let mut canvas2 = Canvas::with_scale(160, 80, 2);
        draw_group_box(&mut canvas2, &text, &theme.paint(), g, label_r, "", true, 11);
        theme.scale = 2;
        let mut paint2 = Canvas::new(320, 160);
        let p = theme.paint();
        draw_group_box(&mut paint2, &text, &p, g.scaled(2), label_r.scaled(2), "", true, 22);
        assert!(canvas2.pixels == paint2.pixels, "both scale-2 paths agree");
        let (x0, y0) = (2 * g.x, 2 * g.y);
        for i in 0..2 {
            assert_eq!(paint2.get(x0 + 100, y0 + i), line(Variant::Blue), "top line row {i}");
        }
        assert_eq!(paint2.get(x0 + 100, y0 + 2), 0, "under the top line");
        let corner = (0..6).flat_map(|y| (0..6).map(move |x| (x, y)));
        assert!(
            corner.map(|(x, y)| paint2.get(x0 + x, y0 + y) >> 24).any(|a| a > 0 && a < 0xFF),
            "the corner is smooth at 2"
        );
    }
}
