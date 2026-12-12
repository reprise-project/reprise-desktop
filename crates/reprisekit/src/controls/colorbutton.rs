//! The Color button: the colour in a black box with a drop arrow, opening a palette popup of 20 swatches. Every function takes the button's logical rect; the draws scale it by `s`.

use crate::access::{self, Tree, accesskit};
use crate::classic::widgets;
use crate::look::Paint;
use crate::look::widgets::{draw_button, draw_button_face};
use crate::pointer::Interaction;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::text::TextRenderer;
use crate::theme::Color;
use accesskit::{NodeId, Role};

/// The popup: 20 swatches in 4 columns, an etched line, Other... and the current colour. Positions are from the button's top-left.
const POPUP: (i32, i32, i32, i32) = (0, 21, 98, 151);
const SWATCHES: usize = 20;
const COLS: usize = 4;
const SWATCH_ORIGIN: (i32, i32) = (5, 26);
const SWATCH_PITCH: i32 = 23;
const SWATCH: i32 = 19;
const POPUP_LINE: (i32, i32, i32) = (4, 92, 141);
const POPUP_OTHER: (i32, i32, i32, i32) = (4, 145, 67, 23);
const POPUP_CURRENT: (i32, i32, i32, i32) = (72, 145, 23, 23);
fn other_label() -> String {
    tr!("colorbutton-other-label")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorButton {
    pub color: Color,
    pub palette: Vec<Color>,
    pub open: bool,
    pub enabled: bool,
    /// The popup's corner where a host showing it on a popup of its own put it ([`popup_rect`]).
    pub at: Option<(i32, i32)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupHit {
    Swatch(usize),
    /// Other..., which the host answers with the Color dialog.
    Other,
    Face,
}

impl ColorButton {
    pub fn new(color: Color, palette: Vec<Color>) -> ColorButton {
        ColorButton {
            color,
            palette,
            open: false,
            enabled: true,
            at: None,
        }
    }

    /// A click on the button: the popup opens or closes. False when disabled.
    pub fn toggle(&mut self) -> bool {
        if !self.enabled {
            return false;
        }
        self.open = !self.open;
        self.at = None;
        true
    }

    /// Other...'s access key, `ch` in either case: the popup closes and the host answers with
    /// the Color dialog, as for a click on it.
    pub fn other_key(&mut self, ch: char) -> bool {
        let hit = self.open
            && ch
                .to_lowercase()
                .eq(crate::text::access_key(&other_label()));
        if hit {
            self.open = false;
        }
        hit
    }

    pub fn pick(&mut self, k: usize) -> bool {
        self.open = false;
        match self.palette.get(k) {
            Some(&c) if c != self.color => {
                self.color = c;
                true
            }
            _ => false,
        }
    }
}

fn other_rect(button: Rect) -> Rect {
    let (x, y, w, h) = POPUP_OTHER;
    Rect::new(button.x + x, button.y + y, w, h)
}

fn swatch_at(button: Rect, k: usize) -> (i32, i32) {
    let (c, r) = ((k % COLS) as i32, (k / COLS) as i32);
    (
        button.x + SWATCH_ORIGIN.0 + c * SWATCH_PITCH,
        button.y + SWATCH_ORIGIN.1 + r * SWATCH_PITCH,
    )
}

/// The button's rect moved so that its popup lands at `b.at`: the popup's parts are laid out
/// from it.
fn popup_button(button: Rect, b: &ColorButton) -> Rect {
    match b.at {
        Some((x, y)) => Rect::new(x - POPUP.0, y - POPUP.1, button.width, button.height),
        None => button,
    }
}

/// Where the popup of the button at `button` shows: under it, or where a host put it.
pub fn popup_rect(button: Rect, b: &ColorButton) -> Rect {
    let o = popup_button(button, b);
    Rect::new(o.x + POPUP.0, o.y + POPUP.1, POPUP.2, POPUP.3)
}

/// The rect a hosted popup opens under: its bottom edge is where the popup's top sits.
pub fn popup_anchor(button: Rect) -> Rect {
    Rect::new(button.x + POPUP.0, button.y, POPUP.2, POPUP.1)
}

/// What (`x`, `y`) hits in the popup of the button at `button`, or `None` outside it. The caller checks the popup is open.
pub fn hit_popup(button: Rect, b: &ColorButton, x: i32, y: i32) -> Option<PopupHit> {
    if !popup_rect(button, b).contains(x, y) {
        return None;
    }
    let button = popup_button(button, b);
    for k in 0..SWATCHES {
        let (sx, sy) = swatch_at(button, k);
        if Rect::new(sx, sy, SWATCH, SWATCH).contains(x, y) {
            return Some(PopupHit::Swatch(k));
        }
    }
    if other_rect(button).contains(x, y) {
        return Some(PopupHit::Other);
    }
    Some(PopupHit::Face)
}

/// Where a face's content sits in a 75x21 button at 100% text: the colour box's left and top
/// inset with the room right of it, the etched line's x from the right edge and its rows' inset
/// at either end, the drop arrow's right edge from the button's. A grown button grows each by
/// the text; the arrow keeps the small controls' size and sits centred down the button.
struct Face {
    swatch: (i32, i32, i32),
    line: (i32, i32),
    arrow_right: i32,
}

const CLASSIC_FACE: Face = Face {
    swatch: (5, 4, 15),
    line: (12, 4),
    arrow_right: 3,
};

/// A styled look's face, its push button over the whole button: the box and line sit a pixel further in and the box is 11 px tall.
const PUSH_FACE: Face = Face {
    swatch: (6, 5, 16),
    line: (13, 5),
    arrow_right: 5,
};

/// `color` in a 1 px `ink` frame filling `r` (device px): the button's colour and a combo row's
/// swatch.
pub fn draw_swatch(c: &mut Canvas, r: Rect, color: Color, ink: Color, s: i32) {
    c.ring_t(r, ink, ink, s);
    c.fill_rect(r.inset(s), color);
}

/// The colour in a black box, an etched line, the drop arrow: on a raised window edge in Classic, on the push button face in a styled look.
pub fn draw(c: &mut Canvas, p: &Paint, button: Rect, b: &ColorButton) {
    let Paint { cs, s, .. } = *p;
    let (color, enabled) = (b.color, b.enabled);
    let r = button.scaled(s);
    let face = if p.look.style().is_some() {
        draw_button_face(c, p, r, enabled, Interaction::Idle);
        &PUSH_FACE
    } else {
        c.fill_rect(r, cs.button_face);
        c.edge_t(r, EdgeStyle::WindowRaised, cs, s);
        &CLASSIC_FACE
    };
    let u = p.text;
    let (x, y, room) = face.swatch;
    let (x, y) = (u.len(x), u.len(y));
    let swatch = Rect::new(x, y, button.width - u.len(room) - x, button.height - 2 * y);
    let swatch = Rect::new(
        r.x + swatch.x * s,
        r.y + swatch.y * s,
        swatch.width * s,
        swatch.height * s,
    );
    draw_swatch(c, swatch, color, cs.button_text, s);
    let (lx, ly) = (button.width - u.len(face.line.0), u.len(face.line.1));
    c.etched_vline_t(
        r.x + lx * s,
        r.y + ly * s,
        r.y + (button.height - ly) * s,
        cs,
        s,
    );
    let ink = if enabled {
        cs.button_text
    } else {
        cs.button_shadow
    };
    let g = s * p.small_k();
    let ax = r.right() - u.len(face.arrow_right) * s - 5 * g;
    let ay = r.y + (r.height - 3 * g) / 2;
    widgets::draw_small_arrow(c, ax, ay, g, ink);
}

/// How far right and down of the open popup its shadow reaches, logical px: only a look with
/// its own popup menus casts one ([`draw_popup`]).
pub fn popup_shadow(theme: &crate::theme::Theme) -> i32 {
    match theme.look.style().and_then(|st| st.menu) {
        Some(_) => crate::controls::menu::level_shadow(theme),
        None => 0,
    }
}

/// The open popup. Under a look with its own popup menus ([`crate::style::MenuLook`]) it is framed and shadowed as a menu with flat swatches; otherwise a raised panel of sunken swatches.
pub fn draw_popup(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    button: Rect,
    b: &ColorButton,
    px: u32,
) {
    let Paint { cs, s, .. } = *p;
    let (current, palette) = (b.color, b.palette.as_slice());
    let popup = popup_rect(button, b).scaled(s);
    let button = popup_button(button, b);
    let menu = p.look.style().and_then(|st| Some((st, st.menu?)));
    match &menu {
        Some((st, m)) => {
            crate::look::styled::menu::draw_shadow(m, c, popup, s);
            crate::look::styled::menu::draw_frame(st, m, c, popup, cs.menu, s);
        }
        None => {
            c.fill_rect(popup, cs.button_face);
            c.edge_t(popup, EdgeStyle::WindowRaised, cs, s);
        }
    }
    for (k, col) in palette.iter().enumerate().take(SWATCHES) {
        let (x, y) = swatch_at(button, k);
        let r = Rect::new(x, y, SWATCH, SWATCH).scaled(s);
        c.fill_rect(r, *col);
        if menu.is_some() {
            c.ring_t(r, cs.button_shadow, cs.button_shadow, s);
        } else {
            c.edge_t(r, EdgeStyle::ButtonSunken, cs, s);
        }
    }
    let (x0, x1, y) = (
        (button.x + POPUP_LINE.0) * s,
        (button.x + POPUP_LINE.1) * s,
        (button.y + POPUP_LINE.2) * s,
    );
    match &menu {
        Some((_, m)) => {
            c.fill_rect(Rect::new(x0, y, x1 - x0, s), m.rule.0);
            c.fill_rect(Rect::new(x0, y + s, x1 - x0, s), m.rule.1);
        }
        None => c.etched_hline_t(x0, x1, y, cs, s),
    }
    draw_button(
        c,
        text,
        p,
        other_rect(button).scaled(s),
        &other_label(),
        false,
        Interaction::Idle,
        true,
        false,
        px,
    );
    let cur = Rect::new(
        button.x + POPUP_CURRENT.0,
        button.y + POPUP_CURRENT.1,
        POPUP_CURRENT.2,
        POPUP_CURRENT.3,
    )
    .scaled(s);
    if menu.is_some() {
        c.fill_rect(cur, current);
        c.ring_t(cur, cs.button_shadow, cs.button_shadow, s);
        return;
    }
    c.ring_t(cur, cs.button_text, cs.button_text, s);
    c.ring_t(cur.inset(s), cs.button_hilight, cs.button_hilight, s);
    c.ring_t(cur.inset(2 * s), cs.button_text, cs.button_text, s);
    c.fill_rect(cur.inset(3 * s), current);
}

/// A colour well valued by its colour as `#rrggbb`, expanded while the palette is open.
pub fn access(
    b: &ColorButton,
    button: Rect,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    let mut n = access::node(Role::ColorWell, button);
    let c = b.color;
    n.set_value(format!("#{:02x}{:02x}{:02x}", c.r, c.g, c.b));
    n.set_expanded(b.open);
    access::focusable(&mut n, b.enabled);
    tree.push(parent, key, n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::classic_paint;

    #[test]
    fn a_click_opens_and_a_swatch_picks() {
        let red = Color::rgb(255, 0, 0);
        let blue = Color::rgb(0, 0, 255);
        let mut b = ColorButton::new(red, vec![red, blue]);
        assert!(b.toggle() && b.open);
        let r = Rect::new(100, 100, 75, 21);
        let (sx, sy) = swatch_at(r, 1);
        assert_eq!(hit_popup(r, &b, sx + 1, sy + 1), Some(PopupHit::Swatch(1)));
        assert_eq!(
            hit_popup(r, &b, r.x + 1, r.y + POPUP.1 + 1),
            Some(PopupHit::Face)
        );
        let (ox, oy, _, _) = POPUP_OTHER;
        assert_eq!(
            hit_popup(r, &b, r.x + ox + 3, r.y + oy + 3),
            Some(PopupHit::Other)
        );
        assert_eq!(
            hit_popup(r, &b, r.x + 1, r.y + 1),
            None,
            "the button is not the popup"
        );
        assert!(b.pick(1) && b.color == blue && !b.open);
        assert!(!b.pick(1), "the same colour again is no change");
        b.enabled = false;
        assert!(!b.toggle() && !b.open);
    }

    /// A button grown for 150% text in each interface at scale 1 and 2: the colour box fills it
    /// with even margins above and below, and the arrow sits centred down it.
    #[test]
    fn a_grown_colour_button_centres_its_box_and_arrow() {
        use crate::interface::Interface;
        let fill = Color::rgb(0x12, 0x9E, 0x34);
        let b = ColorButton::new(fill, vec![fill]);
        let mut got = Vec::new();
        for look in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let theme = crate::interfaces::theme_for(look).with_text_size(150);
            let button = theme.text.rect(Rect::new(0, 0, 75, 21));
            for s in [1, 2] {
                let p = Paint { s, ..theme.paint() };
                let mut c = Canvas::new((button.width * s) as u32, (button.height * s) as u32);
                draw(&mut c, &p, button, &b);
                let h = button.height * s;
                let rows_with = |x: i32, ink: Color| -> Vec<i32> {
                    (0..h).filter(|&y| c.get(x, y) == ink.argb()).collect()
                };
                let filled = rows_with(button.width * s / 3, fill);
                let (top, bottom) = (filled[0], h - 1 - filled[filled.len() - 1]);
                assert_eq!(top, bottom, "{look:?} x{s}: the box's margins");
                assert!(filled.len() as i32 > h / 3, "{look:?} x{s}: the box grows");
                let ink = theme.colors.button_text;
                let tip: Vec<i32> = ((button.width - 11) * s..(button.width - 2) * s)
                    .flat_map(|x| rows_with(x, ink))
                    .collect();
                let (a, z) = (*tip.iter().min().unwrap(), *tip.iter().max().unwrap());
                assert!(
                    (a - (h - 1 - z)).abs() <= s,
                    "{look:?} x{s}: arrow rows {a}..={z} of {h}"
                );
                got.push((format!("{look:?} {s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("colorbutton/grown", &got);
    }

    #[test]
    fn a_blue_colour_button_is_a_push_button_with_its_box_line_and_arrow() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        let theme = theme_for(Interface::Blue);
        let fill = Color::rgb(0x00, 0x4E, 0x98);
        let b = ColorButton::new(fill, vec![fill]);
        let (x0, y0) = (3, 3);
        let mut c = Canvas::new(81, 27);
        c.fill_rect(c.bounds(), Color::rgb(0xF4, 0xF3, 0xEE));
        draw(&mut c, &theme.paint(), Rect::new(x0, y0, 75, 21), &b);
        let at = |x: i32, y: i32| c.get(x0 + x, y0 + y);
        let border = crate::blue::Variant::Blue
            .scheme()
            .push_button
            .normal
            .rim
            .argb();
        let black = 0xFF00_0000;
        for (x, y) in [(5, 1), (40, 1), (40, 19), (1, 10), (73, 10)] {
            assert_eq!(at(x, y), border, "the push button's border at ({x}, {y})");
        }
        for (x, y) in [(6, 5), (58, 5), (6, 15), (58, 15), (30, 5), (30, 15)] {
            assert_eq!(at(x, y), black, "the box's ring at ({x}, {y})");
        }
        assert_ne!(at(5, 10), black, "the box starts at x 6");
        assert_ne!(at(59, 10), black, "the box ends at x 58");
        assert_ne!(at(30, 4), black, "the box starts at row 5");
        assert_ne!(at(30, 16), black, "the box ends at row 15");
        assert_eq!(at(7, 6), fill.argb(), "the colour inside the ring");
        assert_eq!(at(57, 14), fill.argb(), "the colour inside the ring");
        let shadow = theme.colors.button_shadow.argb();
        for y in 5..16 {
            assert_eq!(at(62, y), shadow, "the line's shadow at row {y}");
            assert_eq!(at(63, y), 0xFFFF_FFFF, "the line's hilight at row {y}");
        }
        assert_ne!(at(62, 4), shadow, "the line starts at row 5");
        assert_ne!(at(62, 16), shadow, "the line ends at row 15");
        for (row, x0a, w) in [(9, 65, 5), (10, 66, 3), (11, 67, 1)] {
            for x in x0a - 1..x0a + w + 1 {
                let inside = (x0a..x0a + w).contains(&x);
                assert_eq!(at(x, row) == black, inside, "arrow at ({x}, {row})");
            }
        }
    }

    #[test]
    fn a_greyed_blue_colour_button_draws_the_greyed_push_button() {
        use crate::interface::Interface;
        use crate::interfaces::theme_for;
        let theme = theme_for(Interface::Blue);
        let mut b = ColorButton::new(Color::rgb(0, 0, 0), vec![]);
        b.enabled = false;
        let mut c = Canvas::new(81, 27);
        draw(&mut c, &theme.paint(), Rect::new(3, 3, 75, 21), &b);
        let greyed = crate::blue::Variant::Blue.scheme().push_button.disabled.rim;
        assert_eq!(c.get(3 + 40, 3 + 1), greyed.argb(), "the greyed border");
        assert_eq!(
            c.get(3 + 67, 3 + 9),
            theme.colors.button_shadow.argb(),
            "the arrow greys"
        );
    }

    /// `draw` takes the logical rect, as `hit_popup` does: at scale 2 the colour box's inside starts at twice the logical (6, 5).
    #[test]
    fn draw_scales_the_logical_rect() {
        let theme = crate::theme::Theme::default();
        let red = Color::rgb(255, 0, 0);
        let b = ColorButton::new(red, vec![red]);
        let mut c = Canvas::new(200, 80);
        draw(
            &mut c,
            &classic_paint(&theme.colors, 2),
            Rect::new(10, 10, 75, 21),
            &b,
        );
        assert_eq!(c.get(32, 30), red.argb(), "colour at device (32, 30)");
        assert_ne!(
            c.get(31, 29),
            red.argb(),
            "the box's ring at device (31, 29)"
        );
    }
}
