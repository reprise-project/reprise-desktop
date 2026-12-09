//! Glass's ribbon ([`Part::RibbonBar`] and the rest): a pale blue band behind the quick access
//! and tab rows, a near-white panel shading down to blue over the groups, soft tabs rounded at the
//! top with the current one open into the panel, a faded separator after each group, glassy
//! command boxes, a blue application button and pale key tip badges. Drawn from shapes at the
//! style's scale; dark mode remaps all but the application button, which stays blue.

use super::{Mode, commandbar, dark, doctab};
use crate::raster::Insets;
use crate::shape::{CLEAR, Px, Stops, centre, draw, premul, rounded, rounded4, shares};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

pub const PARTS: [Part; 7] = [
    Part::RibbonBar,
    Part::RibbonPanel,
    Part::RibbonTab,
    Part::RibbonGroup,
    Part::RibbonButton,
    Part::RibbonApp,
    Part::RibbonKeyTip,
];

/// The band behind both rows at 100% text; its last row stretches.
const BAR_H: i32 = 48;
const BAR_STOPS: [Color; 2] = [Color::rgb(0xF0, 0xF5, 0xFB), Color::rgb(0xDC, 0xE7, 0xF5)];

/// The panel: a line the tabs stand on, a face shading down, a deeper row and a closing line.
/// The row over the deeper one stretches.
const PANEL_H: i32 = 94;
const PANEL_LINE: Color = Color::rgb(0xA7, 0xBC, 0xD6);
const PANEL_TOP: Color = Color::rgb(0xFB, 0xFD, 0xFF);
const PANEL_STOPS: [(f64, Color); 3] = [
    (1.0, PANEL_TOP),
    (70.0, Color::rgb(0xEA, 0xF1, 0xFA)),
    (91.0, Color::rgb(0xDB, 0xE6, 0xF5)),
];
const PANEL_FOOT: Color = Color::rgb(0xC6, 0xD6, 0xEB);

/// A group: its height in the panel, the columns its separator takes at its right edge, the rows
/// over which the separator fades in at each end, and a lit group's corner radius.
const GROUP_H: i32 = 88;
const GROUP_W: i32 = 7;
const GROUP_FADE: f64 = 12.0;
const GROUP_RADIUS: f64 = 3.0;
const SEPARATOR: Color = Color::rgb(0xB9, 0xCB, 0xE2);
const SEPARATOR_LIGHT: Color = Color::rgb(0xFF, 0xFF, 0xFF);
const GROUP_LIT_ALPHA: u8 = 0x48;
const GROUP_RIM_ALPHA: u8 = 0xA0;

/// A command's box at 100% text, its fixed rows and corner radius, and the row where its face
/// steps from the pale upper half to the deeper lower half.
const BOX_H: i32 = 22;
const BOX_END: i32 = 3;
const BOX_W: i32 = 2 * BOX_END + 1;
const BOX_TOP: i32 = 11;
const BOX_BOTTOM: i32 = 3;
const BOX_RADIUS: f64 = 2.5;
const BOX_STEP: f64 = 11.0;
pub const BOX_STATES: [State; 5] = [
    State::Normal,
    State::Hot,
    State::Pressed,
    State::Checked,
    State::CheckedHot,
];

/// One state's outline (top and bottom), the light line inside it (none lets the face run to the
/// outline), the rows of shade under its top, and its face's upper and lower halves.
struct BoxInks {
    outline: [Color; 2],
    inner: Option<[Color; 2]>,
    shade: &'static [Color],
    upper: [Color; 2],
    lower: [Color; 2],
}

const HOT: BoxInks = BoxInks {
    outline: [Color::rgb(0xA9, 0xC4, 0xE8), Color::rgb(0x94, 0xB4, 0xDE)],
    inner: Some([Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0xF3, 0xF8, 0xFE)]),
    shade: &[],
    upper: [Color::rgb(0xF4, 0xF9, 0xFF), Color::rgb(0xE7, 0xF0, 0xFC)],
    lower: [Color::rgb(0xD8, 0xE7, 0xFA), Color::rgb(0xCA, 0xDD, 0xF6)],
};

/// Held, a box sinks: no light line, two rows of shade, a deeper face.
const PRESSED: BoxInks = BoxInks {
    outline: [Color::rgb(0x7C, 0x9D, 0xC8), Color::rgb(0x6E, 0x91, 0xBF)],
    inner: None,
    shade: &[Color::rgb(0xB4, 0xC9, 0xE6), Color::rgb(0xC2, 0xD4, 0xEC)],
    upper: [Color::rgb(0xCF, 0xDF, 0xF4), Color::rgb(0xC4, 0xD7, 0xF0)],
    lower: [Color::rgb(0xB7, 0xCD, 0xEB), Color::rgb(0xBC, 0xD1, 0xEE)],
};

/// Latched down (a picked tool), a box keeps a bluer face; lit, it pales a step.
const CHECKED: BoxInks = BoxInks {
    outline: [Color::rgb(0x88, 0xA8, 0xD2), Color::rgb(0x7C, 0x9D, 0xC8)],
    inner: Some([Color::rgb(0xEA, 0xF2, 0xFD), Color::rgb(0xDC, 0xE8, 0xF9)]),
    shade: &[],
    upper: [Color::rgb(0xD6, 0xE5, 0xF8), Color::rgb(0xCC, 0xDE, 0xF5)],
    lower: [Color::rgb(0xBC, 0xD3, 0xF1), Color::rgb(0xC3, 0xD8, 0xF3)],
};

const CHECKED_HOT: BoxInks = BoxInks {
    outline: [Color::rgb(0x7C, 0x9D, 0xC8), Color::rgb(0x70, 0x92, 0xC2)],
    inner: Some([Color::rgb(0xF2, 0xF7, 0xFE), Color::rgb(0xE4, 0xEE, 0xFB)]),
    shade: &[],
    upper: [Color::rgb(0xE0, 0xEC, 0xFB), Color::rgb(0xD5, 0xE5, 0xF9)],
    lower: [Color::rgb(0xC4, 0xD9, 0xF4), Color::rgb(0xCB, 0xDD, 0xF5)],
};

/// The application button: rounded at the top, a glossy upper half over a deeper lower half.
const APP_H: i32 = 23;
const APP_END: i32 = 4;
const APP_W: i32 = 2 * APP_END + 1;
const APP_TOP: i32 = 11;
const APP_BOTTOM: i32 = 3;
const APP_RADIUS: f64 = 3.0;
const APP_STEP: f64 = 11.0;
const APP_STATES: [State; 3] = [State::Normal, State::Hot, State::Pressed];
const APP_OUTLINE: Color = Color::rgb(0x1D, 0x4A, 0x92);
/// Each state's upper half (top, bottom) and lower half (top, bottom).
const APP_FACES: [[Color; 4]; 3] = [
    [
        Color::rgb(0x6A, 0xA3, 0xEC),
        Color::rgb(0x41, 0x82, 0xDD),
        Color::rgb(0x25, 0x63, 0xC6),
        Color::rgb(0x2B, 0x6C, 0xCE),
    ],
    [
        Color::rgb(0x84, 0xB8, 0xF4),
        Color::rgb(0x56, 0x96, 0xE8),
        Color::rgb(0x34, 0x74, 0xD6),
        Color::rgb(0x3D, 0x80, 0xDE),
    ],
    [
        Color::rgb(0x45, 0x7D, 0xCC),
        Color::rgb(0x30, 0x66, 0xBC),
        Color::rgb(0x1C, 0x4F, 0xA6),
        Color::rgb(0x22, 0x58, 0xAE),
    ],
];
const APP_INK: Color = Color::rgb(0xFF, 0xFF, 0xFF);

/// A key tip's badge: a pale rounded box in a grey line.
const TIP_H: i32 = 15;
const TIP_END: i32 = 3;
const TIP_W: i32 = 2 * TIP_END + 1;
const TIP_RADIUS: f64 = 2.0;
const TIP_OUTLINE: Color = Color::rgb(0x76, 0x7E, 0x88);
const TIP_FACE: [Color; 2] = [Color::rgb(0xFF, 0xFF, 0xFF), Color::rgb(0xE1, 0xE6, 0xEC)];
const TIP_GREYED_ALPHA: u8 = 0x98;
const TIP_INK: Color = Color::rgb(0x26, 0x26, 0x26);
const TIP_GREYED_INK: Color = Color::rgb(0x8D, 0x8D, 0x8D);

/// A tab's and a command's label, a group's label, greyed.
const INK: Color = commandbar::INK;
const GROUP_INK: Color = Color::rgb(0x3E, 0x5F, 0x8C);
const GREYED_INK: Color = commandbar::GREYED_INK;

fn c(v: Color) -> Px {
    premul(v, 0xFF)
}

fn between(pair: [Color; 2], t: f64) -> Px {
    Stops(&[(0.0, c(pair[0])), (1.0, c(pair[1]))]).at(t)
}

/// The parts in `mode` at `d`.
pub(super) fn parts(mode: Mode, d: i32) -> Vec<(Part, PartImage)> {
    let remapped = |img: PartImage| match mode {
        Mode::Light => img,
        Mode::Dark => dark::remap_part(img),
    };
    vec![
        (Part::RibbonBar, remapped(bar(d))),
        (Part::RibbonPanel, remapped(panel(d))),
        (Part::RibbonTab, remapped(doctab::tab(d, tab_inks))),
        (Part::RibbonGroup, remapped(group(d))),
        (Part::RibbonButton, remapped(boxes(d))),
        (Part::RibbonApp, app(d)),
        (Part::RibbonKeyTip, remapped(tip(d))),
    ]
}

/// The labels' inks in `mode`: (part, state, ink).
pub(super) fn inks(mode: Mode) -> Vec<(Part, State, Color)> {
    let m = |v: Color| match mode {
        Mode::Light => v,
        Mode::Dark => dark::remap_color(v),
    };
    vec![
        (Part::RibbonTab, State::Normal, m(INK)),
        (Part::RibbonButton, State::Normal, m(INK)),
        (Part::RibbonButton, State::Disabled, m(GREYED_INK)),
        (Part::RibbonGroup, State::Normal, m(GROUP_INK)),
        (Part::RibbonApp, State::Normal, APP_INK),
        (Part::RibbonKeyTip, State::Normal, m(TIP_INK)),
        (Part::RibbonKeyTip, State::Disabled, m(TIP_GREYED_INK)),
    ]
}

fn bar(d: i32) -> PartImage {
    let atlas = draw(1, BAR_H, d, |_, y| {
        between(BAR_STOPS, centre(y as i32, d) / f64::from(BAR_H - 1))
    });
    PartImage::new(atlas, &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(0, BAR_H - 1, 0, 0))
        .at_scale(d)
}

fn panel(d: i32) -> PartImage {
    let stops = PANEL_STOPS.map(|(t, v)| (t, c(v)));
    let atlas = draw(1, PANEL_H, d, |_, y| match y as i32 / d {
        0 => c(PANEL_LINE),
        r if r == PANEL_H - 1 => c(PANEL_LINE),
        r if r == PANEL_H - 2 => c(PANEL_FOOT),
        _ => Stops(&stops).at(centre(y as i32, d)),
    });
    PartImage::new(atlas, &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(0, PANEL_H - 3, 0, 2))
        .at_scale(d)
}

/// The tab: nothing at rest, a pale lit box under the pointer, and the current tab white at the
/// top shading into the panel's top row, in the panel's line.
fn tab_inks(state: State) -> doctab::Inks {
    let a = |v: Color, alpha: u8| premul(v, alpha);
    match state {
        State::Hot => doctab::Inks {
            rim: a(Color::rgb(0xB4, 0xC8, 0xE2), 0xFF),
            inner: a(Color::rgb(0xFF, 0xFF, 0xFF), 0xC0),
            top: a(Color::rgb(0xF5, 0xF9, 0xFE), 0xB0),
            bottom: a(Color::rgb(0xE6, 0xEE, 0xF9), 0x80),
        },
        State::Checked => doctab::Inks {
            rim: c(PANEL_LINE),
            inner: c(Color::rgb(0xFF, 0xFF, 0xFF)),
            top: c(Color::rgb(0xFD, 0xFE, 0xFF)),
            bottom: c(PANEL_TOP),
        },
        _ => doctab::Inks {
            rim: CLEAR,
            inner: CLEAR,
            top: CLEAR,
            bottom: CLEAR,
        },
    }
}

/// How much of the separator shows at design row `row`: it fades in over [`GROUP_FADE`] rows at
/// each end.
fn fade(row: f64) -> f64 {
    let from_end = row.min(f64::from(GROUP_H - 1) - row) + 0.5;
    (from_end / GROUP_FADE).clamp(0.0, 1.0)
}

fn group(d: i32) -> PartImage {
    let k = f64::from(d);
    let fh = GROUP_H * d;
    let (w, h) = (f64::from(GROUP_W) * k, f64::from(GROUP_H) * k);
    let states = [State::Normal, State::Hot];
    let atlas = draw(GROUP_W, GROUP_H * 2, d, |x, y| {
        let lit = y as i32 >= fh;
        let y = if lit { y - f64::from(fh) } else { y };
        let (col, row) = (x as i32 / d, centre(y as i32, d));
        let f = fade(row);
        let line = match col {
            c if c == GROUP_W - 2 => premul(SEPARATOR, (f * 255.0) as u8),
            c if c == GROUP_W - 1 => premul(SEPARATOR_LIGHT, (f * 200.0) as u8),
            _ => CLEAR,
        };
        if !lit {
            return line;
        }
        let outer = rounded(x, y, w - 2.0 * k, h, GROUP_RADIUS * k);
        let inner = rounded(
            x - k,
            y - k,
            w - 4.0 * k,
            h - 2.0 * k,
            (GROUP_RADIUS - 1.0) * k,
        );
        let wash = shares(&[
            (premul(SEPARATOR_LIGHT, GROUP_RIM_ALPHA), outer - inner),
            (premul(SEPARATOR_LIGHT, GROUP_LIT_ALPHA), inner),
        ]);
        crate::shape::over(line, wash)
    });
    PartImage::new(atlas, &states, Layout::Vertical)
        .sizing(Insets::new(GROUP_W - 3, 16, 3, 16))
        .at_scale(d)
}

fn box_inks(state: State) -> Option<&'static BoxInks> {
    match state {
        State::Hot => Some(&HOT),
        State::Pressed => Some(&PRESSED),
        State::Checked => Some(&CHECKED),
        State::CheckedHot => Some(&CHECKED_HOT),
        _ => None,
    }
}

fn boxes(d: i32) -> PartImage {
    let k = f64::from(d);
    let fh = BOX_H * d;
    let (w, h) = (f64::from(BOX_W) * k, f64::from(BOX_H) * k);
    let n = BOX_STATES.len() as i32;
    let atlas = draw(BOX_W, BOX_H * n, d, |x, y| {
        let i = (y as i32 / fh) as usize;
        let Some(ink) = box_inks(BOX_STATES[i]) else {
            return CLEAR;
        };
        let y = y - f64::from(i as i32 * fh);
        let row = centre(y as i32, d);
        let t = row / f64::from(BOX_H - 1);
        let outer = rounded(x, y, w, h, BOX_RADIUS * k);
        let inner = rounded(
            x - k,
            y - k,
            w - 2.0 * k,
            h - 2.0 * k,
            (BOX_RADIUS - 1.0) * k,
        );
        let body = rounded(x - 2.0 * k, y - 2.0 * k, w - 4.0 * k, h - 4.0 * k, 0.0);
        let face = if row < BOX_STEP - 0.5 {
            between(ink.upper, (row - 2.0) / (BOX_STEP - 3.0))
        } else {
            between(
                ink.lower,
                (row - BOX_STEP) / (f64::from(BOX_H) - 3.0 - BOX_STEP),
            )
        };
        let shaded = (row.round() as i32 - 1).try_into().ok();
        let face = match shaded.and_then(|i: usize| ink.shade.get(i)) {
            Some(&shade) => c(shade),
            None => face,
        };
        let inner_ink = ink.inner.map_or(face, |pair| between(pair, t));
        shares(&[
            (between(ink.outline, t), outer - inner),
            (inner_ink, inner - body),
            (face, body),
        ])
    });
    PartImage::new(atlas, &BOX_STATES, Layout::Vertical)
        .sizing(Insets::new(BOX_END, BOX_TOP, BOX_END, BOX_BOTTOM))
        .at_scale(d)
}

fn app(d: i32) -> PartImage {
    let k = f64::from(d);
    let fh = APP_H * d;
    let (w, h) = (f64::from(APP_W) * k, f64::from(APP_H) * k);
    let n = APP_STATES.len() as i32;
    let atlas = draw(APP_W, APP_H * n, d, |x, y| {
        let i = (y as i32 / fh) as usize;
        let face = APP_FACES[i];
        let y = y - f64::from(i as i32 * fh);
        let row = centre(y as i32, d);
        let r = APP_RADIUS * k;
        let outer = rounded4(x, y, w, h, [r, r, 0.0, 0.0]);
        let body = rounded4(x - k, y - k, w - 2.0 * k, h - k, [r - k, r - k, 0.0, 0.0]);
        let fill = if row < APP_STEP - 0.5 {
            between([face[0], face[1]], (row - 1.0) / (APP_STEP - 2.0))
        } else {
            between(
                [face[2], face[3]],
                (row - APP_STEP) / (f64::from(APP_H) - 1.0 - APP_STEP),
            )
        };
        shares(&[(c(APP_OUTLINE), outer - body), (fill, body)])
    });
    PartImage::new(atlas, &APP_STATES, Layout::Vertical)
        .sizing(Insets::new(APP_END, APP_TOP, APP_END, APP_BOTTOM))
        .at_scale(d)
}

fn tip(d: i32) -> PartImage {
    let k = f64::from(d);
    let fh = TIP_H * d;
    let (w, h) = (f64::from(TIP_W) * k, f64::from(TIP_H) * k);
    let states = [State::Normal, State::Disabled];
    let atlas = draw(TIP_W, TIP_H * 2, d, |x, y| {
        let greyed = y as i32 >= fh;
        let y = if greyed { y - f64::from(fh) } else { y };
        let t = centre(y as i32, d) / f64::from(TIP_H - 1);
        let outer = rounded(x, y, w, h, TIP_RADIUS * k);
        let body = rounded(
            x - k,
            y - k,
            w - 2.0 * k,
            h - 2.0 * k,
            (TIP_RADIUS - 1.0) * k,
        );
        let px = shares(&[(c(TIP_OUTLINE), outer - body), (between(TIP_FACE, t), body)]);
        match greyed {
            true => crate::shape::scale(px, f64::from(TIP_GREYED_ALPHA) / 255.0),
            false => px,
        }
    });
    PartImage::new(atlas, &states, Layout::Vertical)
        .sizing(Insets::new(TIP_END, 6, TIP_END, 6))
        .at_scale(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::{Settings, Style, style};
    use crate::pins::fnv;
    use crate::raster::Canvas;

    fn frame(style_: Style, mode: Mode, part: Part, state: State, d: i32) -> Option<Canvas> {
        let st = style(&Settings {
            mode,
            style: style_,
            ..Settings::default()
        })
        .at_scale(d);
        let img = st.part(part)?;
        Some(img.atlas.copy_rect(img.frame(state)))
    }

    fn glass(mode: Mode, part: Part, state: State, d: i32) -> Canvas {
        frame(Style::Glass, mode, part, state, d).expect("Glass draws the ribbon")
    }

    fn states(part: Part) -> &'static [State] {
        match part {
            Part::RibbonTab => &doctab::STATES,
            Part::RibbonGroup => &[State::Normal, State::Hot],
            Part::RibbonButton => &BOX_STATES,
            Part::RibbonApp => &APP_STATES,
            Part::RibbonKeyTip => &[State::Normal, State::Disabled],
            _ => &[State::Normal],
        }
    }

    #[test]
    fn ribbon_parts_pin_per_state_in_light_and_dark_at_scale_1_and_2() {
        let mut got = Vec::new();
        for mode in Mode::ALL {
            for d in [1, 2] {
                for part in PARTS {
                    for &state in states(part) {
                        let h = fnv(&glass(mode, part, state, d));
                        got.push((format!("{part:?} {state:?} {mode:?} {d}"), h));
                    }
                }
            }
        }
        crate::pins::check("glass/ribbon", &got);
    }

    #[test]
    fn onyx_draws_no_ribbon() {
        for part in PARTS {
            assert!(
                frame(Style::Onyx, Mode::Light, part, State::Normal, 1).is_none(),
                "{part:?} is Glass's alone"
            );
        }
    }

    #[test]
    fn each_part_doubles_exactly_at_scale_2() {
        for part in PARTS {
            for &state in states(part) {
                let (one, two) = (
                    glass(Mode::Light, part, state, 1),
                    glass(Mode::Light, part, state, 2),
                );
                assert_eq!(
                    (two.width, two.height),
                    (one.width * 2, one.height * 2),
                    "{part:?} {state:?}"
                );
            }
            let one = style(&Settings::default());
            let two = one.at_scale(2);
            let (a, b) = (one.part(part).unwrap(), two.part(part).unwrap());
            assert_eq!(b.scale, 2, "{part:?}");
            assert_eq!(a.sizing, b.sizing, "{part:?}: design insets");
        }
    }

    #[test]
    fn states_differ_and_boxes_rest_clear() {
        for d in [1, 2] {
            for part in [
                Part::RibbonTab,
                Part::RibbonButton,
                Part::RibbonApp,
                Part::RibbonKeyTip,
                Part::RibbonGroup,
            ] {
                let frames: Vec<Canvas> = states(part)
                    .iter()
                    .map(|&s| glass(Mode::Light, part, s, d))
                    .collect();
                for (i, a) in frames.iter().enumerate() {
                    for b in &frames[i + 1..] {
                        assert_ne!(a, b, "{part:?} at {d}: two states alike");
                    }
                }
            }
            for part in [Part::RibbonTab, Part::RibbonButton] {
                let rest = glass(Mode::Light, part, State::Normal, d);
                assert!(
                    rest.pixels.iter().all(|&p| p >> 24 == 0),
                    "{part:?} at rest is clear"
                );
            }
        }
    }

    #[test]
    fn curved_corners_are_clear_and_soft_at_scale_2() {
        for (part, state) in [
            (Part::RibbonButton, State::Hot),
            (Part::RibbonApp, State::Normal),
            (Part::RibbonKeyTip, State::Normal),
            (Part::RibbonTab, State::Checked),
        ] {
            let c = glass(Mode::Light, part, state, 2);
            assert_eq!(c.get(0, 0) >> 24, 0, "{part:?}'s corner is clear");
            let partial = c.pixels.iter().any(|&p| (1..0xFF).contains(&(p >> 24)));
            assert!(partial, "{part:?} has soft edges at scale 2");
        }
    }

    #[test]
    fn the_open_tab_joins_the_panel_and_the_app_button_stays_blue_in_dark_mode() {
        let tab = glass(Mode::Light, Part::RibbonTab, State::Checked, 1);
        let panel = glass(Mode::Light, Part::RibbonPanel, State::Normal, 1);
        let foot = tab.get(tab.width as i32 / 2, tab.height as i32 - 1);
        assert_eq!(
            foot,
            panel.get(0, 1),
            "the open tab's foot is the panel's top face"
        );
        assert_eq!(
            panel.get(0, 0),
            0xFF00_0000 | 0xA7BCD6,
            "the panel's top line"
        );
        let (light, dark) = (
            glass(Mode::Light, Part::RibbonApp, State::Normal, 1),
            glass(Mode::Dark, Part::RibbonApp, State::Normal, 1),
        );
        assert_eq!(light, dark, "the application button keeps its blue");
        let (light, dark) = (
            glass(Mode::Light, Part::RibbonPanel, State::Normal, 1),
            glass(Mode::Dark, Part::RibbonPanel, State::Normal, 1),
        );
        let luma = |p: u32| (p >> 16 & 0xFF) + (p >> 8 & 0xFF) + (p & 0xFF);
        assert!(
            luma(dark.get(0, 20)) < luma(light.get(0, 20)) / 2,
            "dark mode darkens the panel"
        );
    }
}
