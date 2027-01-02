//! The Color button and its palette popup. Every function takes the button's logical rect; the
//! draws scale it by `s`.

use crate::access::{self, Tree, accesskit};
use crate::gridstep::Step;
use crate::look::Paint;
use crate::look::widgets::{draw_button, draw_button_face, draw_focus_ring, draw_small_arrow};
use crate::pointer::Interaction;
use crate::raster::{Canvas, EdgeStyle, Rect};
use crate::text::TextRenderer;
use crate::theme::{Color, TextUnits};
use accesskit::{NodeId, Role};

/// At 100% text, as all of the popup's parts, which count from its top-left.
const POPUP: (i32, i32) = (98, 151);
const SWATCHES: usize = 20;
const COLS: usize = 4;
const SWATCH_ORIGIN: (i32, i32) = (5, 5);
const SWATCH_PITCH: i32 = 23;
const SWATCH: i32 = 19;
const POPUP_LINE: (i32, i32, i32) = (4, 92, 120);
const POPUP_OTHER: Rect = Rect::new(4, 124, 67, 23);
const POPUP_CURRENT: Rect = Rect::new(72, 124, 23, 23);
fn other_label() -> String {
    tr!("colorbutton-other-label")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColorButton {
    pub color: Color,
    pub palette: Vec<Color>,
    pub open: bool,
    pub enabled: bool,
    /// The popup's corner, where a host shows it on a popup of its own ([`popup_rect`]).
    pub at: Option<(i32, i32)>,
    /// The swatch with the keyboard. `None` while closed, and after a click until the first arrow.
    pub at_swatch: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupHit {
    Swatch(usize),
    /// The host answers it with the Color dialog.
    Other,
    Face,
}

impl ColorButton {
    pub fn new(color: Color, palette: Vec<Color>) -> ColorButton {
        ColorButton { color, palette, open: false, enabled: true, at: None, at_swatch: None }
    }

    /// False when disabled.
    pub fn toggle(&mut self) -> bool {
        if !self.enabled {
            return false;
        }
        self.open = !self.open;
        self.at = None;
        self.at_swatch = None;
        true
    }

    pub fn open_by_key(&mut self) {
        if self.toggle() {
            self.at_swatch = Some(self.current());
        }
    }

    pub fn step(&mut self, step: Step) {
        let at = self.at_swatch.unwrap_or(self.current());
        self.at_swatch = Some(step.from(at, self.palette.len().min(SWATCHES), COLS));
    }

    /// The colour's place in the palette, the first where it is not of it.
    fn current(&self) -> usize {
        self.palette.iter().position(|c| *c == self.color).unwrap_or(0)
    }

    /// `ch` in either case, for Other...'s access key: closes the popup as a click on it does.
    pub fn other_key(&mut self, ch: char) -> bool {
        let hit = self.open && ch.to_lowercase().eq(crate::text::access_key(&other_label()));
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

fn part(popup: Rect, u: TextUnits, r: Rect) -> Rect {
    let r = u.rect(r);
    Rect::new(popup.x + r.x, popup.y + r.y, r.width, r.height)
}

fn swatch_at(popup: Rect, u: TextUnits, k: usize) -> Rect {
    let (c, r) = ((k % COLS) as i32, (k / COLS) as i32);
    let (x, y) = (SWATCH_ORIGIN.0 + c * SWATCH_PITCH, SWATCH_ORIGIN.1 + r * SWATCH_PITCH);
    part(popup, u, Rect::new(x, y, SWATCH, SWATCH))
}

/// Under the button, or where a host put it.
pub fn popup_rect(button: Rect, b: &ColorButton, u: TextUnits) -> Rect {
    let (x, y) = b.at.unwrap_or((button.x, button.bottom()));
    let (w, h) = u.size(POPUP);
    Rect::new(x, y, w, h)
}

/// `None` outside the popup. The caller checks that it is open.
pub fn hit_popup(button: Rect, b: &ColorButton, u: TextUnits, x: i32, y: i32) -> Option<PopupHit> {
    let popup = popup_rect(button, b, u);
    if !popup.contains(x, y) {
        return None;
    }
    if let Some(k) = (0..SWATCHES).find(|&k| swatch_at(popup, u, k).contains(x, y)) {
        return Some(PopupHit::Swatch(k));
    }
    if part(popup, u, POPUP_OTHER).contains(x, y) {
        return Some(PopupHit::Other);
    }
    Some(PopupHit::Face)
}

/// A 75x21 button's content at 100% text: `swatch` is the colour box's left and top inset and the
/// room right of it, `line` the etched line's x from the right edge and its rows' inset,
/// `arrow_right` the arrow's right edge from the button's.
struct Face {
    swatch: (i32, i32, i32),
    line: (i32, i32),
    arrow_right: i32,
}

const CLASSIC_FACE: Face = Face { swatch: (5, 4, 15), line: (12, 4), arrow_right: 3 };

const PUSH_FACE: Face = Face { swatch: (6, 5, 16), line: (13, 5), arrow_right: 5 };

/// `r` is in device px.
pub fn draw_swatch(c: &mut Canvas, r: Rect, color: Color, ink: Color, s: i32) {
    c.ring_t(r, ink, ink, s);
    c.fill_rect(r.inset(s), color);
}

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
    let swatch =
        Rect::new(r.x + swatch.x * s, r.y + swatch.y * s, swatch.width * s, swatch.height * s);
    draw_swatch(c, swatch, color, cs.button_text, s);
    let (lx, ly) = (button.width - u.len(face.line.0), u.len(face.line.1));
    c.etched_vline_t(r.x + lx * s, r.y + ly * s, r.y + (button.height - ly) * s, cs, s);
    let ink = if enabled { cs.button_text } else { cs.button_shadow };
    let g = s * p.small_k();
    let ax = r.right() - u.len(face.arrow_right) * s - 5 * g;
    draw_small_arrow(c, g, Rect::new(ax, r.y, 5 * g, r.height), ink);
}

/// Logical px right and down of the open popup; only a look with its own popup menus casts a
/// shadow.
pub fn popup_shadow(theme: &crate::theme::Theme) -> i32 {
    match theme.look.style().and_then(|st| st.menu) {
        Some(_) => crate::controls::menu::level_shadow(theme),
        None => 0,
    }
}

/// A look with its own popup menus ([`crate::style::MenuLook`]) frames and shadows the popup as a
/// menu, with flat swatches.
pub fn draw_popup(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    button: Rect,
    b: &ColorButton,
    px: u32,
) {
    let Paint { cs, s, text: u, .. } = *p;
    let (current, palette) = (b.color, b.palette.as_slice());
    let at = popup_rect(button, b, u);
    let popup = at.scaled(s);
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
    let line = crate::schemes::line(cs);
    for (k, col) in palette.iter().enumerate().take(SWATCHES) {
        let r = swatch_at(at, u, k).scaled(s);
        c.fill_rect(r, *col);
        if menu.is_some() {
            c.ring_t(r, line, line, s);
        } else {
            c.edge_t(r, EdgeStyle::ButtonSunken, cs, s);
        }
        if b.at_swatch == Some(k) {
            draw_focus_ring(c, p, r.inset(-2 * s), cs.button_text);
        }
    }
    let (x0, x1, y) = (
        (at.x + u.len(POPUP_LINE.0)) * s,
        (at.x + u.len(POPUP_LINE.1)) * s,
        (at.y + u.len(POPUP_LINE.2)) * s,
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
        part(at, u, POPUP_OTHER).scaled(s),
        &other_label(),
        false,
        Interaction::Idle,
        true,
        false,
        px,
    );
    let cur = part(at, u, POPUP_CURRENT).scaled(s);
    if menu.is_some() {
        c.fill_rect(cur, current);
        c.ring_t(cur, line, line, s);
        return;
    }
    c.ring_t(cur, cs.button_text, cs.button_text, s);
    c.ring_t(cur.inset(s), cs.button_hilight, cs.button_hilight, s);
    c.ring_t(cur.inset(2 * s), cs.button_text, cs.button_text, s);
    c.fill_rect(cur.inset(3 * s), current);
}

/// A colour well valued `#rrggbb`, with the palette's buttons in it while that is open. Returns the
/// node with the keyboard.
pub fn access(
    b: &ColorButton,
    button: Rect,
    u: TextUnits,
    tree: &mut Tree,
    parent: NodeId,
    key: impl std::hash::Hash,
) -> NodeId {
    let mut n = access::node(Role::ColorWell, button);
    let c = b.color;
    n.set_value(c.hex());
    // AT-SPI hears no value of a colour well.
    n.set_description(c.hex());
    n.set_expanded(b.open);
    access::focusable(&mut n, b.enabled);
    let mut focus = tree.push(parent, key, n);
    if !b.open {
        return focus;
    }
    let (well, popup) = (focus, popup_rect(button, b, u));
    for (k, c) in b.palette.iter().enumerate().take(SWATCHES) {
        let name = tr!("colordlg-well", n = k + 1, color = c.hex());
        let mut n = access::button(swatch_at(popup, u, k), &name, true, false);
        n.set_selected(*c == b.color);
        let id = tree.push(well, k, n);
        if b.at_swatch == Some(k) {
            focus = id;
        }
    }
    let other = access::button(part(popup, u, POPUP_OTHER), &other_label(), true, false);
    tree.push(well, "other", other);
    focus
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
        let hit = |x, y| hit_popup(r, &b, TextUnits::ONE, r.x + x, r.bottom() + y);
        assert_eq!(hit(29, 6), Some(PopupHit::Swatch(1)));
        assert_eq!(hit(1, 1), Some(PopupHit::Face));
        assert_eq!(hit(7, 127), Some(PopupHit::Other));
        assert_eq!(hit(1, -1), None, "the button is not the popup");
        assert!(b.pick(1) && b.color == blue && !b.open);
        assert!(!b.pick(1), "the same colour again is no change");
        b.enabled = false;
        assert!(!b.toggle() && !b.open);
    }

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
                let scaled = theme.scaled(s);
                let p = scaled.paint();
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
                assert!((a - (h - 1 - z)).abs() <= s, "{look:?} x{s}: arrow rows {a}..={z} of {h}");
                got.push((format!("{look:?} {s}"), crate::pins::fnv(&c)));
                let greyed = ColorButton { enabled: false, ..b.clone() };
                draw(&mut c, &p, button, &greyed);
                got.push((format!("{look:?} greyed {s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("colorbutton/grown", &got);
    }

    #[test]
    fn the_popup_with_the_keyboard_in_it_grows_with_the_text() {
        let palette = crate::schemes::PALETTE;
        let mut b = ColorButton::new(palette[1], palette.to_vec());
        b.open_by_key();
        let mut got = Vec::new();
        use crate::interface::Interface::{Blue, Classic, Glass};
        for look in [Classic, Blue, Glass] {
            for (size, s) in [(100, 1), (150, 1), (200, 1), (200, 2)] {
                let theme = crate::interfaces::theme_for(look).with_text_size(size);
                let scaled = theme.scaled(s);
                let p = scaled.paint();
                let popup = popup_rect(Rect::new(0, 0, 75, 0), &b, p.text).scaled(s);
                let mut c = Canvas::new(popup.width as u32, popup.height as u32);
                let (text, px) = (TextRenderer::load(&theme.fonts), theme.fonts.size_px);
                draw_popup(&mut c, &text, &p, Rect::new(0, 0, 75, 0), &b, px);
                got.push((format!("{look:?} {size} {s}"), crate::pins::fnv(&c)));
            }
        }
        crate::pins::check("colorbutton/popup", &got);
    }

    #[test]
    fn draw_scales_the_logical_rect() {
        let theme = crate::theme::Theme::default();
        let red = Color::rgb(255, 0, 0);
        let b = ColorButton::new(red, vec![red]);
        let mut c = Canvas::new(200, 80);
        draw(&mut c, &classic_paint(&theme.colors, 2), Rect::new(10, 10, 75, 21), &b);
        assert_eq!(c.get(32, 30), red.argb(), "colour at device (32, 30)");
        assert_ne!(c.get(31, 29), red.argb(), "the box's ring at device (31, 29)");
    }
}
