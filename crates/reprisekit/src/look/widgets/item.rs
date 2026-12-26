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
    (p.look.style()).and_then(|st| st.dimmed_on_selection).unwrap_or(p.cs.gray_text)
}

/// Text of less weight than `main` on `ground`, such as a size, a time or a list's heading: greyed
/// text is too pale to read. A look that boxes its items keeps its own grey.
pub fn note_ink(p: &Paint, ground: Color, main: Color) -> Color {
    let grey = p.cs.gray_text;
    if crate::schemes::is_high_contrast(p.cs) {
        return main;
    }
    if boxed(p) {
        return grey;
    }
    (0..=240)
        .step_by(16)
        .map(|n| grey.toward(main, n))
        .find(|ink| ink.contrast(ground) >= 4.5)
        .unwrap_or(main)
}

/// A list's word about itself, such as that it is empty, or a cue in italics: `main` on High
/// Contrast's glass, else greyed.
pub fn message_ink(p: &Paint, main: Color) -> Color {
    if crate::look::panel::in_contrast(p) { main } else { p.cs.gray_text }
}

/// True when the look boxes its items, whether or not `m` draws anything. A selection greys with
/// `m.dim` or in an inactive window; `r` is device px.
pub fn draw_item(c: &mut Canvas, p: &Paint, r: Rect, m: Mark) -> bool {
    let m = Mark { dim: m.dim || !p.active, ..m };
    p.look.style().is_some_and(|st| styled::item::draw_item(st, c, r, m, p.s))
}

/// `p` for a list or tree, which a look that boxes its items draws without the focus (`!focused`)
/// as in an inactive window.
pub fn pane<'a>(p: &Paint<'a>, focused: bool) -> Paint<'a> {
    Paint { active: p.active && (focused || !boxed(p)), ..*p }
}

pub fn boxes_desktop(p: &Paint) -> bool {
    p.look.style().is_some_and(|st| st.part(crate::style::Part::DesktopItem).is_some())
}

/// False, drawing nothing, in a look without one.
pub fn draw_desktop_item(c: &mut Canvas, p: &Paint, r: Rect, m: Mark) -> bool {
    p.look.style().is_some_and(|st| styled::item::draw_desktop_item(st, c, r, m, p.s))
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
    p.look.style().is_some_and(|st| st.part(crate::style::Part::TreeExpander).is_some())
}

/// Centred on device point `at`; false in a look without one, which keeps Classic's box.
pub fn draw_expander(c: &mut Canvas, p: &Paint, at: (i32, i32), expanded: bool, hot: bool) -> bool {
    let look = p.small_look(c);
    let p = &p.small(&look);
    p.look.style().is_some_and(|st| styled::item::draw_expander(st, c, at, expanded, hot, p.s))
}

/// `g` is the device px per box px of Classic's 9 px box.
pub fn draw_expander_or_box(c: &mut Canvas, p: &Paint, at: (i32, i32), expanded: bool, g: i32) {
    if !draw_expander(c, p, at, expanded, false) {
        crate::classic::widgets::draw_tree_box(c, p.cs, at, g, expanded);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;

    #[test]
    fn a_note_reads_at_4_5_to_1_and_stays_lighter_than_the_text_beside_it() {
        let classic = theme_for(Interface::Classic);
        let schemes = crate::schemes::SCHEMES.iter().map(|(name, cs)| (name.to_string(), cs));
        let blue = crate::blue::Tone::ALL
            .map(|v| (format!("Blue {:?} dark {}", v.variant, v.dark), &v.scheme().system));
        for (name, cs) in schemes.chain(blue) {
            let p = Paint { cs, ..classic.paint() };
            for (on, ground, main) in [
                ("window", cs.window, cs.window_text),
                ("face", cs.button_face, cs.button_text),
                ("menu", cs.menu, cs.menu_text),
            ] {
                let ink = note_ink(&p, ground, main);
                let (was, is) = (cs.gray_text.contrast(ground), ink.contrast(ground));
                println!("| {name} | {on} | {was:.2} | {is:.2} | {:.2} |", main.contrast(ground));
                assert!(is >= 4.5, "{name}: {ink:?} on its {on} is {is:.2}:1");
                let full = crate::schemes::is_high_contrast(cs);
                assert_eq!(ink == main, full, "{name}: {ink:?} beside {main:?} on its {on}");
            }
        }
        let glass = theme_for(Interface::Glass);
        let cs = &glass.colors;
        assert_eq!(note_ink(&glass.paint(), cs.window, cs.window_text), cs.gray_text);
    }
}
