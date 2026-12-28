//! Glass's command bar: the band, the boxes behind a lit command, and the round help mark. Drawn
//! from shapes at the style's scale; dark mode remaps them.

use crate::raster::Insets;
use crate::shape::{
    Px, Stops, centre, draw, ellipse, opaque, premul, rounded, scaled, shares, stroke,
};
use crate::style::{Part, PartImage, State};
use crate::theme::Color;

/// The band's height at 100% text, and the rows at its top and bottom that keep theirs. The flat
/// rows between stretch.
pub const BAR_H: i32 = 31;
pub(super) const BAR_TOP: i32 = 15;
pub(super) const BAR_BOTTOM: i32 = 3;
pub(super) const BAR_W: i32 = 3;

const BAR_TOP_STOPS: [(f64, Color); 2] =
    [(0.0, Color::rgb(0xFA, 0xFC, 0xFD)), (14.0, Color::rgb(0xE6, 0xF0, 0xFA))];
const BAR_FLAT_STOPS: [(f64, Color); 2] =
    [(15.0, Color::rgb(0xDC, 0xE6, 0xF4)), (27.0, Color::rgb(0xDD, 0xE9, 0xF7))];
const BAR_EDGE_ROWS: [Color; 3] =
    [Color::rgb(0xE4, 0xEF, 0xFB), Color::rgb(0xCD, 0xDA, 0xEA), FOOT_LINE];
/// A document strip under the band stands its tabs on it too.
pub(super) const FOOT_LINE: Color = Color::rgb(0xA0, 0xAF, 0xC3);
/// White over the band in its end columns, above the edge rows.
pub(super) const BAR_END_LIGHT: u8 = 0x80;

/// A command's box at 100% text, and its rows that keep their height.
pub const BOX_H: i32 = 24;
pub(super) const BOX_END: i32 = 3;
pub(super) const BOX_W: i32 = 2 * BOX_END + 1;
pub(super) const BOX_TOP: i32 = 12;
pub(super) const BOX_BOTTOM: i32 = 3;
pub(super) const BOX_RADIUS: f64 = 2.5;

const BOX_STATES: [State; 3] = [State::Normal, State::Hot, State::Pressed];

/// Pairs run top to bottom. Without `inner` the face runs to the outline; `shade` is rows under the
/// top.
pub(super) struct BoxInks {
    pub(super) outline: [Color; 2],
    pub(super) inner: Option<[Color; 2]>,
    pub(super) shade: &'static [Color],
    pub(super) upper: [Color; 2],
    pub(super) lower: [Color; 2],
}

const HOT: BoxInks = BoxInks {
    outline: [Color::rgb(0xBB, 0xCA, 0xDB), Color::rgb(0xAA, 0xBC, 0xD5)],
    inner: Some([Color::rgb(0xFD, 0xFE, 0xFF), Color::rgb(0xEF, 0xF4, 0xF9)]),
    shade: &[],
    upper: [Color::rgb(0xF8, 0xFB, 0xFE), Color::rgb(0xED, 0xF2, 0xFA)],
    lower: [Color::rgb(0xD7, 0xE4, 0xF4), Color::rgb(0xC1, 0xD2, 0xE8)],
};

/// Held, a box sinks.
const PRESSED: BoxInks = BoxInks {
    outline: HOT.outline,
    inner: None,
    shade: &[Color::rgb(0xC9, 0xD4, 0xE4), Color::rgb(0xD4, 0xDE, 0xEA)],
    upper: [Color::rgb(0xE1, 0xEB, 0xF5), Color::rgb(0xD8, 0xE4, 0xF1)],
    lower: [Color::rgb(0xCF, 0xDB, 0xEC), Color::rgb(0xCF, 0xDC, 0xED)],
};

/// A command's label and arrows.
pub const INK: Color = Color::rgb(0x1E, 0x39, 0x5B);
pub const GREYED_INK: Color = Color::rgb(0x8D, 0x9A, 0xAB);

/// The help mark's disc.
pub const HELP: i32 = 16;
const HELP_RIM: [Color; 2] = [Color::rgb(0x86, 0x88, 0x8C), Color::rgb(0x9C, 0x9E, 0xA2)];
const HELP_RING: Color = Color::rgb(0xD4, 0xD6, 0xDC);
const HELP_BODY_LIT: Color = Color::rgb(0x86, 0xA4, 0xEC);
const HELP_BODY: Color = Color::rgb(0x2A, 0x52, 0xC4);
const HELP_BODY_DEEP: Color = Color::rgb(0x12, 0x34, 0x96);
const HELP_GLOSS: u8 = 0x48;
const HELP_MARK: Color = Color::rgb(0xFF, 0xFF, 0xFF);
/// The question mark's hook: the radius of its circle round (8, 6.3), and the row where the dot's
/// gap starts.
const HOOK_RADIUS: f64 = 2.3;
const HOOK_STEM_END: f64 = 9.6;
const HOOK_WIDTH: f64 = 1.7;
const DOT_Y: f64 = 11.9;
const DOT_RADIUS: f64 = 1.0;

pub fn parts(d: i32) -> [(Part, PartImage); 3] {
    [(Part::CommandBar, band(d)), (Part::CommandButton, boxes(d)), (Part::CommandHelp, help(d))]
}

fn band(d: i32) -> PartImage {
    let top = BAR_TOP_STOPS.map(|(t, v)| (t, opaque(v)));
    let flat = BAR_FLAT_STOPS.map(|(t, v)| (t, opaque(v)));
    let atlas = draw(BAR_W, BAR_H, d, |x, y| {
        let row = centre(y as i32, d);
        let edge_from = BAR_H - BAR_BOTTOM;
        if row > f64::from(edge_from) - 0.5 {
            let i = (row.round() as i32 - edge_from).clamp(0, BAR_BOTTOM - 1);
            return opaque(BAR_EDGE_ROWS[i as usize]);
        }
        let face =
            if row < f64::from(BAR_TOP) - 0.5 { Stops(&top).at(row) } else { Stops(&flat).at(row) };
        let col = centre(x as i32, d);
        if col < 0.5 || col > f64::from(BAR_W) - 1.5 {
            crate::shape::over(premul(Color::rgb(0xFF, 0xFF, 0xFF), BAR_END_LIGHT), face)
        } else {
            face
        }
    });
    PartImage::new(atlas, &[State::Normal], d).sizing(Insets::new(1, BAR_TOP, 1, BAR_BOTTOM))
}

fn inks(state: State) -> Option<&'static BoxInks> {
    match state {
        State::Hot => Some(&HOT),
        State::Pressed => Some(&PRESSED),
        _ => None,
    }
}

fn boxes(d: i32) -> PartImage {
    box_part(&BOX_STATES, inks, (BOX_H, BOX_TOP, BOX_BOTTOM), d)
}

/// The boxes of a command bar or a ribbon at 100% text, `h` rows of which `top` and `bottom` keep
/// their height. The face steps to its deeper half under `top`. Clear where `inks` is None.
pub(super) fn box_part(
    states: &[State],
    inks: impl Fn(State) -> Option<&'static BoxInks>,
    (h, top, bottom): (i32, i32, i32),
    d: i32,
) -> PartImage {
    let k = f64::from(d);
    let fh = h * d;
    let n = states.len() as i32;
    let step = f64::from(top);
    let (w, ht) = (f64::from(BOX_W) * k, f64::from(h) * k);
    let atlas = draw(BOX_W, h * n, d, |x, y| {
        let i = (y as i32 / fh) as usize;
        let Some(ink) = inks(states[i]) else {
            return crate::shape::CLEAR;
        };
        let y = y - f64::from(i as i32 * fh);
        let row = centre(y as i32, d);
        let t = row / f64::from(h - 1);
        let outer = rounded(x, y, w, ht, BOX_RADIUS * k);
        let inner = rounded(x - k, y - k, w - 2.0 * k, ht - 2.0 * k, (BOX_RADIUS - 1.0) * k);
        let body = rounded(x - 2.0 * k, y - 2.0 * k, w - 4.0 * k, ht - 4.0 * k, 0.0);
        let face = if row < step - 0.5 {
            between(ink.upper, (row - 2.0) / (step - 3.0))
        } else {
            between(ink.lower, (row - step) / (f64::from(h) - 3.0 - step))
        };
        let shaded = (row.round() as i32 - 1).try_into().ok();
        let face = match shaded.and_then(|i: usize| ink.shade.get(i)) {
            Some(&shade) => opaque(shade),
            None => face,
        };
        let inner_ink = ink.inner.map_or(face, |pair| between(pair, t));
        shares(&[(between(ink.outline, t), outer - inner), (inner_ink, inner - body), (face, body)])
    });
    PartImage::new(atlas, states, d).sizing(Insets::new(BOX_END, top, BOX_END, bottom))
}

pub(super) fn between(pair: [Color; 2], t: f64) -> Px {
    Stops(&[(0.0, opaque(pair[0])), (1.0, opaque(pair[1]))]).at(t)
}

/// Design px: an arc from the left of its circle over the top to below its right, then the stem.
fn hook() -> Vec<(f64, f64)> {
    let (cx, cy) = (8.0, 6.3);
    let mut pts: Vec<(f64, f64)> = (0..=10)
        .map(|i| {
            let a = std::f64::consts::PI * (1.0 + 1.35 * f64::from(i) / 10.0);
            (cx + HOOK_RADIUS * a.cos(), cy + HOOK_RADIUS * a.sin())
        })
        .collect();
    pts.push((cx, 8.4));
    pts.push((cx, HOOK_STEM_END));
    pts
}

pub(super) fn help(d: i32) -> PartImage {
    let k = f64::from(d);
    let mid = f64::from(HELP) / 2.0;
    let hook = scaled(&hook(), k);
    let rim = [(0.0, opaque(HELP_RIM[0])), (1.0, opaque(HELP_RIM[1]))];
    let body =
        [(0.0, opaque(HELP_BODY_LIT)), (0.55, opaque(HELP_BODY)), (1.0, opaque(HELP_BODY_DEEP))];
    let atlas = draw(HELP, HELP, d, |x, y| {
        let disc = |r: f64| ellipse(x, y, mid * k, mid * k, r * k, r * k);
        let (outer, ring, inside) = (disc(mid), disc(mid - 1.0), disc(mid - 2.0));
        let cy = centre(y as i32, d);
        let lit = crate::shape::radial(x, y, mid * k, 4.0 * k, 7.0 * k, 9.0 * k, &Stops(&body));
        let gloss = ellipse(x, y, mid * k, 4.2 * k, 4.6 * k, 3.4 * k);
        let face = crate::shape::over(premul(Color::rgb(0xFF, 0xFF, 0xFF), HELP_GLOSS), lit);
        let face = crate::shape::mix(lit, face, gloss);
        let mark = stroke(x, y, &hook, HOOK_WIDTH * k)
            .max(ellipse(x, y, mid * k, DOT_Y * k, DOT_RADIUS * k, DOT_RADIUS * k))
            .min(1.0);
        let face = crate::shape::mix(face, opaque(HELP_MARK), mark);
        shares(&[
            (Stops(&rim).at(cy / f64::from(HELP - 1)), outer - ring),
            (opaque(HELP_RING), ring - inside),
            (face, inside),
        ])
    });
    let mut img = PartImage::new(atlas, &[State::Normal], d);
    img.true_size = true;
    img
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::{Mode, Settings, style};
    use crate::raster::{Canvas, Rect};

    fn frame(part: Part, mode: Mode, state: State, d: i32) -> Canvas {
        let st = style(&crate::glass::in_mode(mode)).at_scale(d);
        let img = st.part(part).expect("the part is built");
        let r = img.frame(state);
        let mut c = Canvas::new(r.width as u32, r.height as u32);
        for y in 0..r.height {
            for x in 0..r.width {
                c.put_raw(x, y, img.atlas.get(r.x + x, r.y + y));
            }
        }
        c
    }

    use crate::pins::fnv;

    const PARTS: [(Part, &[State]); 3] = [
        (Part::CommandBar, &[State::Normal]),
        (Part::CommandButton, &BOX_STATES),
        (Part::CommandHelp, &[State::Normal]),
    ];

    #[test]
    fn command_bar_parts_pin_per_state_in_light_and_dark_at_scale_1_and_2() {
        let mut got = Vec::new();
        for mode in [Mode::Light, Mode::Dark] {
            for d in [1, 2] {
                for (part, states) in PARTS {
                    for &state in states {
                        let h = fnv(&frame(part, mode, state, d));
                        got.push((format!("{part:?} {state:?} {mode:?} {d}"), h));
                    }
                }
            }
        }
        crate::pins::check("glass/commandbar", &got);
    }

    fn sum(p: u32) -> u32 {
        (p & 0xFF) + (p >> 8 & 0xFF) + (p >> 16 & 0xFF)
    }

    #[test]
    fn the_client_top_edge_over_the_glass_closes_the_band_off_with_a_dark_line() {
        use crate::glass::tint::split;
        use crate::shape::{over, pack};
        for mode in [Mode::Light, Mode::Dark] {
            let st = style(&crate::glass::in_mode(mode));
            let glass = st.part(Part::MaxClientGlass).unwrap();
            let edge = st.part(Part::ClientTopEdge).expect("Glass closes its glass off");
            let on_glass = |row: i32| {
                let (g, e) = (glass.frame(State::Normal), edge.frame(State::Normal));
                let under = split(glass.atlas.get(g.x, g.y));
                pack(over(split(edge.atlas.get(e.x, e.y + row)), under))
            };
            let top = frame(Part::CommandBar, mode, State::Normal, 1).get(1, 0);
            let (light, dark) = (sum(on_glass(0)), sum(on_glass(1)));
            assert!(dark + 0x60 <= light, "{mode:?}: the dark row under the light one");
            // A pale band meets the dark row; a dark band, the light row over it.
            let parted = match mode {
                Mode::Light => dark + 0x60 <= sum(top),
                Mode::Dark => sum(top) + 0x60 <= light,
            };
            assert!(parted, "{mode:?}: the edge parts the glass from the band's top {top:08x}");
        }
    }

    #[test]
    fn onyx_keeps_its_own_band_top_and_no_client_top_edge() {
        let st = style(&Settings { style: crate::glass::Style::Onyx, ..Settings::default() });
        assert!(st.part(Part::ClientTopEdge).is_none());
    }

    #[test]
    fn the_help_mark_is_a_blue_disc_with_white_in_it_and_clear_corners_light_and_dark() {
        for mode in [Mode::Light, Mode::Dark] {
            let c = frame(Part::CommandHelp, mode, State::Normal, 1);
            assert_eq!((c.width, c.height), (HELP as u32, HELP as u32));
            assert_eq!(c.get(0, 0) >> 24, 0, "a clear corner");
            let blue = |p: u32| (p & 0xFF) > (p >> 16 & 0xFF) + 0x40;
            assert!(blue(c.get(4, 9)), "the body is blue: {:08x}", c.get(4, 9));
            let lightest = (7..9)
                .flat_map(|x| (11..13).map(move |y| (x, y)))
                .map(|(x, y)| c.get(x, y))
                .map(|p| (p & 0xFF).min(p >> 8 & 0xFF).min(p >> 16 & 0xFF))
                .max()
                .unwrap();
            assert!(lightest > 0xD0, "{mode:?}: the mark's dot is white: {lightest:02x}");
        }
    }

    #[test]
    fn a_wide_band_keeps_its_bottom_line() {
        let one = style(&Settings::default());
        let mut c = Canvas::new(80, BAR_H as u32);
        one.draw(&mut c, Rect::new(0, 0, 80, BAR_H), Part::CommandBar, State::Normal, 1);
        assert_eq!(c.get(40, BAR_H - 1), 0xFFA0_AFC3, "a wide band keeps its bottom line");
    }
}
