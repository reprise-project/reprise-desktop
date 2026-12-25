//! Glass's field frame, drop-down list, combo drop button and spin button
//! parts, drawn at the output scale.

use crate::glass::Mode;
use crate::glass::dark::remap_color;
use crate::raster::{Canvas, Insets};
use crate::shape::{
    CLEAR, Glyph, Px, Stops, centre, draw, glyph, over, premul, rounded, rounded4, scale, shares,
};
use crate::style::{DropList, DropShadow, Layout, Part, PartImage, State};
use crate::theme::Color;

const DROP_LIST: DropList = DropList {
    top: Color::rgb(0x80, 0x83, 0x8B),
    sides: Color::rgb(0xC4, 0xC5, 0xD1),
    bottom: Color::rgb(0xD0, 0xD9, 0xE4),
    top_corners: Color::rgb(0xDC, 0xDE, 0xDF),
    bottom_corners: Color::rgb(0xF0, 0xEF, 0xF3),
    shadow: Some(&DROP_SHADOW),
};

/// The list's shadow, shared by menus, from a box offset right and down so each strip fades in a
/// few px along and out to nothing past the list.
const DROP_SHADOW: DropShadow = DropShadow { opacity: 0.5, blur: 1.2, spread: 2.0, inset: 7.0 };

pub fn drop_list(mode: Mode) -> DropList {
    match mode {
        Mode::Light => DROP_LIST,
        Mode::Dark => DropList {
            top: remap_color(DROP_LIST.top),
            sides: remap_color(DROP_LIST.sides),
            bottom: remap_color(DROP_LIST.bottom),
            top_corners: remap_color(DROP_LIST.top_corners),
            bottom_corners: remap_color(DROP_LIST.bottom_corners),
            ..DROP_LIST
        },
    }
}

const STATES: [State; 4] = [State::Normal, State::Hot, State::Pressed, State::Disabled];

const FIELD_STATES: [State; 4] = [State::Normal, State::Hot, State::Focused, State::Disabled];

type Line = [Color; 4];

const FIELD_LINES: [Line; 4] = [
    [
        Color::rgb(0xA9, 0xAA, 0xB1),
        Color::rgb(0xE1, 0xE2, 0xE9),
        Color::rgb(0xDA, 0xDD, 0xE5),
        Color::rgb(0xE2, 0xE8, 0xEE),
    ],
    [
        Color::rgb(0x53, 0x8C, 0xBE),
        Color::rgb(0xC3, 0xD7, 0xEC),
        Color::rgb(0xB5, 0xD1, 0xE9),
        Color::rgb(0xC5, 0xDF, 0xF1),
    ],
    [
        Color::rgb(0x3C, 0x73, 0xA9),
        Color::rgb(0xB3, 0xCB, 0xE6),
        Color::rgb(0xA1, 0xC4, 0xE2),
        Color::rgb(0xB5, 0xD5, 0xEC),
    ],
    [Color::rgb(0xAC, 0xAD, 0xAD); 4],
];

/// At rest, hovered and focused, light enough to stand off the dark window; a greyed field's are
/// the light one's remapped.
const DARK_FIELD_LINES: [Line; 3] = [
    [
        Color::rgb(0x8A, 0x8B, 0x92),
        Color::rgb(0x84, 0x85, 0x8C),
        Color::rgb(0x84, 0x85, 0x8C),
        Color::rgb(0x87, 0x8B, 0x90),
    ],
    [
        Color::rgb(0x5F, 0x98, 0xD0),
        Color::rgb(0x6F, 0x90, 0xB4),
        Color::rgb(0x6F, 0x90, 0xB4),
        Color::rgb(0x73, 0x95, 0xB6),
    ],
    [
        Color::rgb(0x6A, 0xA6, 0xE0),
        Color::rgb(0x70, 0x96, 0xBE),
        Color::rgb(0x70, 0x96, 0xBE),
        Color::rgb(0x74, 0x9A, 0xC0),
    ],
];

const FIELD: i32 = 5;

const FIELD_RADIUS: f64 = 1.5;

/// The field line's inner corners: no more than 1 px, so the stretched
/// middle row and column inside the line stay clear.
const FIELD_INNER_RADIUS: f64 = 1.0;

#[derive(Clone, Copy)]
enum Fill {
    Run([Color; 2]),
    Split { at: f64, upper: [Color; 2], lower: [Color; 2] },
}

#[derive(Clone, Copy)]
struct Face {
    line: Color,
    inner_top: Color,
    inner_sides: [Color; 2],
    inner_bottom: Color,
    fill: Fill,
}

const HOT_LINE: Color = Color::rgb(0x3B, 0x77, 0xAD);

const HELD_LINE: Color = Color::rgb(0x2B, 0x5B, 0x87);

const HELD_SIDES: [Color; 2] = [Color::rgb(0xA8, 0xB9, 0xC5), Color::rgb(0x51, 0x8B, 0xB3)];

const LIST_CHEVRON_ROW: i32 = 9;

const LIST: [Face; 4] = [
    Face {
        line: Color::rgb(0x6D, 0x6D, 0x6D),
        inner_top: Color::rgb(0xFC, 0xFB, 0xFC),
        inner_sides: [Color::rgb(0xFA, 0xFB, 0xFB), Color::rgb(0xF2, 0xF3, 0xF3)],
        inner_bottom: Color::rgb(0xF2, 0xF3, 0xF3),
        fill: Fill::Split {
            at: LIST_CHEVRON_ROW as f64 + 1.0,
            upper: [Color::rgb(0xF2, 0xF1, 0xF2), Color::rgb(0xEA, 0xE9, 0xEA)],
            lower: [Color::rgb(0xDC, 0xDB, 0xDC), Color::rgb(0xCD, 0xCC, 0xCD)],
        },
    },
    Face {
        line: HOT_LINE,
        inner_top: Color::rgb(0xFA, 0xFD, 0xFD),
        inner_sides: [Color::rgb(0xF8, 0xFD, 0xFE), Color::rgb(0xE8, 0xF5, 0xFD)],
        inner_bottom: Color::rgb(0xE7, 0xF4, 0xFC),
        fill: Fill::Split {
            at: LIST_CHEVRON_ROW as f64 + 1.0,
            upper: [Color::rgb(0xE9, 0xF5, 0xFD), Color::rgb(0xD8, 0xEE, 0xFC)],
            lower: [Color::rgb(0xBC, 0xE2, 0xFD), Color::rgb(0xA4, 0xD4, 0xF5)],
        },
    },
    Face {
        line: HELD_LINE,
        inner_top: Color::rgb(0x94, 0xA6, 0xB2),
        inner_sides: HELD_SIDES,
        inner_bottom: Color::rgb(0x62, 0xA7, 0xD6),
        fill: Fill::Split {
            at: LIST_CHEVRON_ROW as f64 + 2.0,
            upper: [Color::rgb(0xDD, 0xEB, 0xF6), Color::rgb(0xC2, 0xE2, 0xF6)],
            lower: [Color::rgb(0x95, 0xCB, 0xEF), Color::rgb(0x62, 0xA7, 0xD6)],
        },
    },
    Face {
        line: Color::rgb(0xAB, 0xAF, 0xB3),
        inner_top: Color::rgb(0xFC, 0xFB, 0xFC),
        inner_sides: [Color::rgb(0xFC, 0xFB, 0xFC); 2],
        inner_bottom: Color::rgb(0xFC, 0xFB, 0xFC),
        fill: Fill::Run([Color::rgb(0xF3, 0xF4, 0xF4); 2]),
    },
];

const DROP_CHEVRON_ROW: i32 = 10;

const DROP_HOT: Face = Face {
    line: HOT_LINE,
    inner_top: Color::rgb(0xFA, 0xFD, 0xFD),
    inner_sides: [Color::rgb(0xFA, 0xFD, 0xFD); 2],
    inner_bottom: Color::rgb(0xFA, 0xFD, 0xFD),
    fill: Fill::Split {
        at: DROP_CHEVRON_ROW as f64 + 1.0,
        upper: [Color::rgb(0xE9, 0xF5, 0xFD), Color::rgb(0xD8, 0xEE, 0xFC)],
        lower: [Color::rgb(0xBC, 0xE2, 0xFD), Color::rgb(0xA6, 0xD6, 0xF6)],
    },
};

const DROP_HELD: Face = Face {
    line: HELD_LINE,
    inner_top: Color::rgb(0x9B, 0xAC, 0xB8),
    inner_sides: HELD_SIDES,
    inner_bottom: Color::rgb(0x5F, 0xA4, 0xD2),
    fill: Fill::Split {
        at: DROP_CHEVRON_ROW as f64 + 2.0,
        upper: [Color::rgb(0xDE, 0xEB, 0xF7), Color::rgb(0xC2, 0xE2, 0xF6)],
        lower: [Color::rgb(0x95, 0xCB, 0xEF), Color::rgb(0x5F, 0xA4, 0xD2)],
    },
};

const SPIN: [Face; 4] = [
    Face {
        line: Color::rgb(0xA9, 0xAA, 0xB1),
        inner_top: Color::rgb(0xFC, 0xFB, 0xFC),
        inner_sides: [Color::rgb(0xFA, 0xFB, 0xFB), Color::rgb(0xF2, 0xF3, 0xF3)],
        inner_bottom: Color::rgb(0xF2, 0xF3, 0xF3),
        fill: Fill::Run([Color::rgb(0xF2, 0xF1, 0xF2), Color::rgb(0xE7, 0xE6, 0xE7)]),
    },
    Face {
        line: HOT_LINE,
        inner_top: Color::rgb(0xFA, 0xFD, 0xFD),
        inner_sides: [Color::rgb(0xF8, 0xFD, 0xFE), Color::rgb(0xF4, 0xF9, 0xFE)],
        inner_bottom: Color::rgb(0xE8, 0xF4, 0xFC),
        fill: Fill::Run([Color::rgb(0xE8, 0xF5, 0xFD), Color::rgb(0xD0, 0xEA, 0xFC)]),
    },
    Face {
        line: HELD_LINE,
        inner_top: Color::rgb(0x6B, 0x88, 0x9D),
        inner_sides: [Color::rgb(0x6B, 0x88, 0x9D), Color::rgb(0x50, 0x78, 0x95)],
        inner_bottom: Color::rgb(0x8E, 0xC6, 0xEA),
        fill: Fill::Run([Color::rgb(0xC0, 0xE0, 0xF6), Color::rgb(0x92, 0xC8, 0xEB)]),
    },
    Face {
        line: Color::rgb(0xBC, 0xBD, 0xBD),
        inner_top: Color::rgb(0xED, 0xEC, 0xED),
        inner_sides: [Color::rgb(0xED, 0xEC, 0xED); 2],
        inner_bottom: Color::rgb(0xED, 0xEC, 0xED),
        fill: Fill::Run([Color::rgb(0xED, 0xEC, 0xED); 2]),
    },
];

#[derive(Clone, Copy)]
struct Chevron {
    glyph: Glyph,
    size: i32,
    at: (i32, i32),
    ink: [Color; 2],
}

const BLACK: Color = Color::rgb(0, 0, 0);

const GREYED_CHEVRON: Color = Color::rgb(0xAC, 0xAD, 0xAD);

const LIST_CHEVRON: Chevron =
    Chevron { glyph: Glyph::ArrowDown, size: 9, at: (10, LIST_CHEVRON_ROW - 3), ink: [BLACK; 2] };

const DROP_CHEVRON: Chevron =
    Chevron { glyph: Glyph::ArrowDown, size: 9, at: (4, DROP_CHEVRON_ROW - 3), ink: [BLACK; 2] };

const SPIN_CHEVRON: Chevron = Chevron {
    glyph: Glyph::ArrowUp,
    size: 7,
    at: (4, 1),
    ink: [Color::rgb(0x6C, 0x7D, 0xD0), Color::rgb(0x4B, 0x52, 0x75)],
};

const SPIN_GREYED_INK: [Color; 2] = [Color::rgb(0xC1, 0xC1, 0xC3), Color::rgb(0x79, 0x7B, 0x81)];

const LIST_SIZE: (i32, i32) = (23, 21);
const LIST_RADIUS: f64 = 3.0;

const DROP_SIZE: (i32, i32) = (17, 23);
const DROP_RADII: [f64; 4] = [0.0, FIELD_RADIUS, FIELD_RADIUS, 0.0];

const SPIN_SIZE: (i32, i32) = (15, 9);

/// Takes the scale.
type Paint = fn(i32) -> PartImage;

pub fn painters() -> [(Part, Paint); 5] {
    [
        (Part::EditBorder, field_part),
        (Part::ComboList, list_part),
        (Part::ComboDrop, drop_part),
        (Part::SpinUp, |d| spin_part(Glyph::ArrowUp, d)),
        (Part::SpinDown, |d| spin_part(Glyph::ArrowDown, d)),
    ]
}

#[cfg(test)]
pub fn parts(d: i32) -> [(Part, PartImage); 5] {
    painters().map(|(part, paint)| (part, paint(d)))
}

fn field_part(d: i32) -> PartImage {
    field_in(&FIELD_LINES, d)
}

/// [`DARK_FIELD_LINES`], drawn as they are.
pub(super) fn dark_field(d: i32) -> PartImage {
    let greyed = FIELD_LINES[3].map(remap_color);
    let [rest, hot, focused] = DARK_FIELD_LINES;
    field_in(&[rest, hot, focused, greyed], d)
}

fn field_in(lines: &[Line; 4], d: i32) -> PartImage {
    let d = d.max(1);
    PartImage {
        border_only: true,
        ..PartImage::new(
            stack(lines.iter().map(|l| field_frame(l, d))),
            &FIELD_STATES,
            Layout::Vertical,
        )
        .sizing(Insets::new(2, 2, 2, 2))
        .at_scale(d)
    }
}

/// [`super::navrow::flat_field`], clear inside.
pub(super) fn contrast_field(cs: &crate::theme::ColorScheme, d: i32) -> PartImage {
    let frames = super::navrow::flat_field(cs, &FIELD_STATES, (FIELD, FIELD), None, d);
    PartImage { border_only: true, ..frames }
}

/// The left columns and the right ones, the chevron's among them, stay put. A taller list repeats a
/// row in the light half and one in the shaded half, so its face steps and its chevron sits in the
/// middle.
fn list_part(d: i32) -> PartImage {
    let d = d.max(1);
    PartImage::new(
        stack(STATES.iter().zip(&LIST).map(|(&st, f)| {
            let chevron = Chevron { ink: chevron_ink(st), ..LIST_CHEVRON };
            button(LIST_SIZE, [LIST_RADIUS; 4], d, Some(f), chevron)
        })),
        &STATES,
        Layout::Vertical,
    )
    .sizing(Insets::new(4, 13, 18, 2))
    .two_bands(7, 13)
    .at_scale(d)
}

/// From a column right of the drop rect's left edge to the field's own right edge, over the field's
/// top and bottom lines. A button grown with the text repeats a row above the chevron and one
/// below, so it stays centred.
fn drop_part(d: i32) -> PartImage {
    let d = d.max(1);
    PartImage::new(
        stack(STATES.iter().map(|&st| {
            let face = match st {
                State::Hot => Some(&DROP_HOT),
                State::Pressed => Some(&DROP_HELD),
                _ => None,
            };
            let chevron = Chevron { ink: chevron_ink(st), ..DROP_CHEVRON };
            button(DROP_SIZE, DROP_RADII, d, face, chevron)
        })),
        &STATES,
        Layout::Vertical,
    )
    .sizing(Insets::new(2, 14, 2, 2))
    .two_bands(DROP_CHEVRON_ROW - 2, DROP_CHEVRON_ROW + 4)
    .outset(Insets::new(-1, 2, 2, 2))
    .at_scale(d)
}

fn spin_part(glyph: Glyph, d: i32) -> PartImage {
    let d = d.max(1);
    let frames = STATES.iter().zip(&SPIN).map(|(&st, f)| {
        let ink = match st {
            State::Disabled => SPIN_GREYED_INK,
            _ => SPIN_CHEVRON.ink,
        };
        let chevron = Chevron { glyph, ink, ..SPIN_CHEVRON };
        button(SPIN_SIZE, [0.0; 4], d, Some(f), chevron)
    });
    PartImage::new(stack(frames), &STATES, Layout::Vertical)
        .sizing(Insets::new(2, 6, 2, 2))
        .at_scale(d)
}

fn chevron_ink(state: State) -> [Color; 2] {
    match state {
        State::Disabled => [GREYED_CHEVRON; 2],
        _ => [BLACK; 2],
    }
}

fn solid(c: Color) -> Px {
    premul(c, 255)
}

fn run(c: [Color; 2], a: f64, b: f64, y: f64) -> Px {
    let t = if b != a { (y - a) / (b - a) } else { 0.0 };
    Stops(&[(0.0, solid(c[0])), (1.0, solid(c[1]))]).at(t)
}

fn field_frame(line: &Line, d: i32) -> Canvas {
    let k = f64::from(d);
    let n = f64::from(FIELD);
    draw(FIELD, FIELD, d, |x, y| {
        let cover = rounded(x, y, n * k, n * k, FIELD_RADIUS * k)
            - rounded(x - k, y - k, (n - 2.0) * k, (n - 2.0) * k, FIELD_INNER_RADIUS * k);
        if cover <= 0.0 {
            return CLEAR;
        }
        let (cx, cy) = (centre(x as i32, d), centre(y as i32, d));
        let far = [cy, cx, n - 1.0 - cx, n - 1.0 - cy];
        let near = far.iter().copied().fold(f64::INFINITY, f64::min);
        let sides: Vec<usize> = (0..4).filter(|&i| far[i] == near).collect();
        let each = cover.clamp(0.0, 1.0) / sides.len() as f64;
        let parts: Vec<(Px, f64)> = sides.iter().map(|&i| (solid(line[i]), each)).collect();
        shares(&parts)
    })
}

fn button(
    size: (i32, i32),
    radii: [f64; 4],
    d: i32,
    face: Option<&Face>,
    chevron: Chevron,
) -> Canvas {
    let (w, h) = size;
    let base = face.map(|f| {
        let last = f64::from(h - 3);
        ringed4(w, h, radii, 2, d, |_, y, ring| match (ring, f.fill) {
            (0, _) => solid(f.line),
            (1, _) if y < 1.5 => solid(f.inner_top),
            (1, _) if y > f64::from(h) - 2.5 => solid(f.inner_bottom),
            (1, _) => run(f.inner_sides, 1.0, f64::from(h - 2), y),
            (_, Fill::Run(c)) => run(c, 2.0, last, y),
            (_, Fill::Split { at, upper, .. }) if y < at - 0.5 => run(upper, 2.0, at - 1.0, y),
            (_, Fill::Split { at, lower, .. }) => run(lower, at, last, y),
        })
    });
    let mask = glyph(chevron.glyph, chevron.size, d, 1.0, solid(BLACK));
    let s = chevron.size;
    let (n, top) = (s / 2, (s - s / 2) / 2);
    let (wide, tip) = match chevron.glyph {
        Glyph::ArrowDown => (s - top - n, s - 1 - top),
        _ => (top + n - 1, top),
    };
    let (ox, oy) = (chevron.at.0 * d, chevron.at.1 * d);
    let row = (w * d) as usize;
    draw(w, h, d, |x, y| {
        let (xi, yi) = (x as i32, y as i32);
        let under = base.as_ref().map_or(CLEAR, |b| b[yi as usize * row + xi as usize]);
        let (gx, gy) = (xi - ox, yi - oy);
        if gx < 0 || gy < 0 || gx >= mask.width as i32 || gy >= mask.height as i32 {
            return under;
        }
        let cover = f64::from(mask.get(gx, gy) >> 24) / 255.0;
        if cover == 0.0 {
            return under;
        }
        let ink = run(chevron.ink, f64::from(wide), f64::from(tip), centre(gy, d));
        over(scale(ink, cover), under)
    })
}

fn ringed4(
    w: i32,
    h: i32,
    r: [f64; 4],
    n: usize,
    d: i32,
    paint: impl Fn(f64, f64, usize) -> Px,
) -> Vec<Px> {
    let k = f64::from(d);
    let mut out = Vec::with_capacity((w * h * d * d) as usize);
    for y in 0..h * d {
        for x in 0..w * d {
            let cover = |i: usize| {
                let i = i as f64;
                rounded4(
                    f64::from(x) - i * k,
                    f64::from(y) - i * k,
                    f64::from(w) * k - 2.0 * i * k,
                    f64::from(h) * k - 2.0 * i * k,
                    r.map(|r| ((r - i) * k).max(0.0)),
                )
            };
            let mut parts = Vec::with_capacity(n + 1);
            let mut outer = cover(0);
            for i in 0..=n {
                let inner = if i < n { cover(i + 1) } else { 0.0 };
                if outer > inner {
                    parts.push((paint(centre(x, d), centre(y, d), i), outer - inner));
                }
                outer = inner;
            }
            out.push(shares(&parts));
        }
    }
    out
}

fn stack(frames: impl Iterator<Item = Canvas>) -> Canvas {
    Canvas::stacked(&frames.collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use crate::controls::combo::{self, Combo};
    use crate::interface::Interface;
    use crate::interfaces::theme_for;
    use crate::look::widgets::{
        ComboLook, draw_combo_drop, draw_combo_frame, draw_disabled_field, draw_edit_field,
    };
    use crate::pointer::Interaction;
    use crate::raster::{Canvas, Rect};
    use crate::style::{Part, State};
    use crate::theme::Color;

    #[test]
    fn the_list_shadow_fades_out_and_in_and_spares_the_list() {
        let sh = super::DROP_SHADOW;
        let (w, h) = (100.0, 60.0);
        let a = |x: f64, y: f64| (sh.alpha(w, h, x, y) * 255.0).round() as i32;
        let out: Vec<i32> = (0..5).map(|o| a(w + o as f64 + 0.5, 30.5)).collect();
        assert_eq!(out, [114, 84, 43, 13, 2], "next to the list and out");
        assert!(out.windows(2).all(|p| p[0] > p[1]), "fades out, {out:?}");
        assert!(out[4] <= 3, "nearly clear at the reach, {out:?}");
        assert_eq!(a(w + 5.5, 30.5), 0, "nothing past the reach");
        let down: Vec<i32> = (0..10).map(|y| a(w + 0.5, y as f64 + 0.5)).collect();
        assert!(down.windows(2).all(|p| p[0] <= p[1]), "fades in, {down:?}");
        assert!(down[3] < 10 && down[9] >= 105, "{down:?}");
        assert_eq!(a(50.5, 30.5), 0, "clear under the list");
        assert!(a(w + 0.5, h + 0.5) > a(w + 2.5, h + 2.5));
    }

    fn inputs(state: State) -> (bool, Interaction) {
        match state {
            State::Disabled => (false, Interaction::Idle),
            State::Hot => (true, Interaction::Hot),
            State::Pressed => (true, Interaction::Pressed),
            _ => (true, Interaction::Idle),
        }
    }

    #[track_caller]
    fn pin(c: &Canvas, x: i32, y: i32, rgb: u32, what: &str) {
        assert_eq!(c.get(x, y), 0xFF00_0000 | rgb, "{what}: ({x}, {y}) is {rgb:06X}");
    }

    fn face(w: u32, h: u32) -> Canvas {
        let mut c = Canvas::new(w, h);
        c.fill_rect(c.bounds(), Color::rgb(0xEF, 0xEE, 0xEF));
        c
    }

    #[test]
    fn the_clipboard_history_s_field_holds_the_focus_under_glass() {
        use crate::controls::cliphistory::{self, ClipHistory};
        let text = crate::text::TextRenderer::load(&crate::theme::FontConfig::default());
        let theme = theme_for(Interface::Glass);
        let m = ClipHistory::new(Vec::new());
        let c = cliphistory::draw(&theme, &text, &m, false, None);
        let f = cliphistory::layout(&m, &theme.look.controls_at_100()).field;
        let at = crate::flyout::margin(&theme);
        pin(
            &c,
            at.left + f.x + f.width / 2,
            at.top + f.y,
            0x3C73A9,
            "the field's focused top line",
        );
    }

    #[test]
    fn glass_fields_on_a_scale_2_canvas_double_every_pixel() {
        use crate::look::styled::fixture::doubles;
        let theme = theme_for(Interface::Glass);
        let p = theme.paint();
        let draw = |c: &mut Canvas| {
            c.fill_rect(Rect::new(0, 0, 146, 50), Color::rgb(0xEF, 0xEE, 0xEF));
            draw_edit_field(c, &p, Rect::new(2, 2, 60, 21), p.cs.window, true, Interaction::Idle);
            let r = Rect::new(2, 26, 140, 21);
            let drop = Rect::new(r.right() - 18, r.y + 2, 16, 17);
            c.fill_rect(r, p.cs.window);
            let look = ComboLook {
                enabled: true,
                focused: false,
                ptr: Interaction::Idle,
                editable: false,
            };
            draw_combo_frame(c, &p, r, drop, p.cs.window, look);
            draw_combo_drop(c, &p, drop, true, Interaction::Idle, false);
        };
        let mut one = Canvas::new(146, 50);
        draw(&mut one);
        let mut two = Canvas::with_scale(146, 50, 2);
        draw(&mut two);
        assert!(doubles(&one, &two), "every pixel covers 2x2 device pixels");
    }

    #[test]
    fn glass_fields_at_paint_scale_2_double_every_pixel() {
        use crate::classic::widgets::Arrow;
        use crate::look::styled::fixture::doubles_at_paint_scale_2;
        use crate::look::widgets::{draw_spin_buttons, draw_spin_field};
        let draw = |c: &mut Canvas, p: &crate::look::Paint| {
            let s = p.s;
            let white = p.cs.window;
            let edits =
                [(false, Interaction::Idle), (false, Interaction::Hot), (true, Interaction::Idle)];
            for (i, (focused, ptr)) in edits.into_iter().enumerate() {
                let r = Rect::new(2, 2 + 24 * i as i32, 60, 21).scaled(s);
                draw_edit_field(c, p, r, white, focused, ptr);
            }
            draw_disabled_field(c, p, Rect::new(2, 74, 60, 21).scaled(s));
            for (i, state) in
                [State::Normal, State::Hot, State::Pressed, State::Disabled].into_iter().enumerate()
            {
                let (enabled, ptr) = inputs(state);
                for (col, editable) in [(0, false), (1, true)] {
                    let x = 66 + 84 * col;
                    let y = 2 + 24 * i as i32;
                    let r = Rect::new(x, y, 80, 21).scaled(s);
                    let drop = Rect::new(x + 62, y + 2, 16, 17).scaled(s);
                    c.fill_rect(r, white);
                    let look = ComboLook { enabled, focused: false, ptr, editable };
                    draw_combo_frame(c, p, r, drop, white, look);
                    draw_combo_drop(c, p, drop, enabled, ptr, editable);
                }
            }
            let lit = [
                (true, None),
                (true, Some((Arrow::Up, Interaction::Hot))),
                (true, Some((Arrow::Down, Interaction::Pressed))),
                (false, None),
            ];
            for (i, (enabled, lit)) in lit.into_iter().enumerate() {
                let y = 2 + 24 * i as i32;
                let r = Rect::new(236, y, 40, 21).scaled(s);
                // The field takes device rects, the buttons logical ones.
                let up = Rect::new(259, y + 2, 15, 8);
                let down = Rect::new(259, y + 11, 15, 8);
                draw_spin_field(c, p, r, up.scaled(s), down.scaled(s), enabled);
                draw_spin_buttons(c, p, up, down, enabled, lit);
            }
        };
        assert!(
            doubles_at_paint_scale_2(Interface::Glass, 280, 98, draw),
            "every Glass field part at s = 2 is its s = 1 pixels doubled"
        );
    }

    fn open_list(mode: crate::glass::Mode, s: i32) -> (Canvas, Combo, combo::Layout) {
        let theme = crate::interfaces::theme_with(
            Interface::Glass,
            crate::blue::Variant::default(),
            false,
            &crate::glass::Settings { mode, ..crate::glass::Settings::default() },
        );
        let p = crate::look::Paint { s, ..theme.paint() };
        let mut cb = Combo::new(&["Show", "Hide", "Only"], 0, 8);
        cb.toggle();
        let lay = combo::layout(&cb, Rect::new(2, 2, 279, 23), &theme.look.controls_at_100());
        let mut c = Canvas::new(300 * s as u32, 80 * s as u32);
        c.fill_rect(c.bounds(), Color::rgb(0xFF, 0xFF, 0xFF));
        let text = crate::text::TextRenderer::load(&theme.fonts);
        combo::draw_list(
            &mut c,
            &text,
            &p,
            &cb.items,
            cb.open,
            cb.top,
            cb.rows,
            lay.list,
            lay.scrollbar,
            None,
            theme.fonts.size_px * s as u32,
        );
        (c, cb, lay)
    }

    #[test]
    fn a_glass_open_list_at_scale_2_doubles_its_frame_and_redraws_its_shadow() {
        let (one, ..) = open_list(crate::glass::Mode::Light, 1);
        let (two, ..) = open_list(crate::glass::Mode::Light, 2);
        let shade = |c: &Canvas, x: i32, y: i32| (c.get(x, y) & 0xFF) as i32;
        assert_ne!(shade(&two, 562, 70), shade(&two, 563, 70), "smooth at 2");
        assert!((shade(&two, 563, 71) - shade(&one, 281, 35)).abs() <= 6);
        for y in 20..72 {
            for x in (100..281).chain(0..4) {
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    assert_eq!(
                        two.get(2 * x + dx, 2 * y + dy),
                        one.get(x, y),
                        "({x}, {y}) doubled"
                    );
                }
            }
        }
    }

    use crate::pins::fnv;

    fn frame(part: Part, state: State, d: i32) -> Canvas {
        let (_, img) = super::parts(d).into_iter().find(|(p, _)| *p == part).unwrap();
        img.atlas.copy_rect(img.frame(state))
    }

    #[test]
    fn glass_fields_pins_at_scale_1_and_2() {
        let got: Vec<(String, u64)> = super::parts(1)
            .into_iter()
            .zip(super::parts(2))
            .flat_map(|((p, one), (_, two))| {
                [(format!("{p:?} @1"), fnv(&one.atlas)), (format!("{p:?} @2"), fnv(&two.atlas))]
            })
            .collect();
        crate::pins::check("glass/field_parts", &got);
    }

    fn soft(c: &Canvas, x0: i32, y0: i32, n: i32) -> bool {
        (y0..y0 + n).any(|y| {
            (x0..x0 + n).any(|x| {
                let a = c.get(x, y) >> 24;
                a > 0 && a < 255
            })
        })
    }

    #[test]
    fn rounded_edges_leave_no_dark_fringe() {
        let lum = |p: u32| (p >> 16 & 0xFF) + (p >> 8 & 0xFF) + (p & 0xFF);
        for d in [1, 2] {
            for (part, st, line) in [
                (Part::ComboList, State::Normal, 0x6D6D6D),
                (Part::ComboList, State::Hot, 0x3B77AD),
                (Part::ComboDrop, State::Hot, 0x3B77AD),
            ] {
                let f = frame(part, st, d);
                let mut c = face(f.width, f.height);
                c.blit_over(0, 0, &f);
                for y in 0..c.height as i32 {
                    for x in 0..c.width as i32 {
                        let p = c.get(x, y);
                        if f.get(x, y) & 0xFF_FFFF == 0 && f.get(x, y) >> 24 > 0 {
                            continue;
                        }
                        let chevron = (8 * d..14 * d).contains(&y) && (4 * d..19 * d).contains(&x);
                        assert!(
                            chevron || lum(p) >= lum(line),
                            "{part:?} {st:?} at {d}: ({x}, {y}) is {p:08X}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn every_chevron_row_is_whole_at_1_and_soft_at_2() {
        let dark = |c: &Canvas, y: i32| {
            (0..c.width as i32).any(|x| {
                let p = c.get(x, y);
                p >> 24 == 255 && (p & 0xFF) < 0xD8 && (p >> 8 & 0xFF) < 0xC8
            })
        };
        for (part, rows) in [
            (Part::ComboList, 9..13),
            (Part::ComboDrop, 10..14),
            (Part::SpinUp, 3..6),
            (Part::SpinDown, 3..6),
        ] {
            for st in super::STATES {
                let one = frame(part, st, 1);
                for y in rows.clone() {
                    assert!(dark(&one, y), "{part:?} {st:?}: chevron row {y}");
                }
            }
        }
        let drop = frame(Part::ComboDrop, State::Normal, 2);
        assert_eq!(drop.get(17, 21), 0xFF00_0000, "the drop chevron's middle at 2");
        assert!(soft(&drop, 8, 20, 20), "its slanted sides are soft at 2");
    }

    #[test]
    fn a_glass_list_is_drawn_anew_at_scale_2() {
        let theme = theme_for(Interface::Glass).scaled(2);
        let p = theme.paint();
        let r = Rect::new(4, 4, 280, 42);
        let drop = Rect::new(r.right() - 36, r.y + 4, 32, 34);
        let mut c = face(292, 50);
        let look =
            ComboLook { enabled: true, focused: false, ptr: Interaction::Idle, editable: false };
        draw_combo_frame(&mut c, &p, r, drop, p.cs.window, look);
        pin(&c, 120, 4, 0x6D6D6D, "the outline's first row");
        pin(&c, 120, 5, 0x6D6D6D, "and its second");
        let corner: Vec<u32> = (4..8).map(|i| c.get(i, 4 + (7 - i)) & 0xFF).collect();
        assert!(corner.iter().any(|&v| v > 0x70 && v < 0xF0), "a soft corner: {corner:X?}");
    }

    #[test]
    fn a_dark_fields_edge_reads_at_3_to_1_on_the_window_on_every_side() {
        use crate::glass::{Mode, Settings, Style, style};
        for look in [Style::Glass, Style::Onyx] {
            let s = Settings { style: look, mode: Mode::Dark, ..Settings::default() };
            for d in [1, 2] {
                let st = style(&s).at_scale(d);
                let window = st.colors.window;
                for state in [State::Normal, State::Hot, State::Focused] {
                    let (w, h) = (40 * d, 20 * d);
                    let mut c = Canvas::new(w as u32, h as u32);
                    c.fill_rect(Rect::new(0, 0, w, h), window);
                    st.draw(&mut c, Rect::new(0, 0, w, h), Part::EditBorder, state, d);
                    for (side, (x, y)) in [
                        ("top", (w / 2, 0)),
                        ("left", (0, h / 2)),
                        ("right", (w - 1, h / 2)),
                        ("bottom", (w / 2, h - 1)),
                    ] {
                        let p = c.pixels[(y * w + x) as usize];
                        let edge = Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8);
                        let k = edge.contrast(window);
                        assert!(
                            k >= 3.0,
                            "{look:?} {state:?} @{d}: the {side} edge {p:08X} reads at {k:.2}:1"
                        );
                    }
                }
            }
        }
    }
}
