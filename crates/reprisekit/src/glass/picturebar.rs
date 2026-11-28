//! Glass's picture strip: a pale glass band across a viewer's foot, the clear pill its buttons sit
//! in, the joined Previous and Next halves, the large round Slide Show button and the glyphs, and
//! the pale ground behind a picture. Drawn from shapes at the style's scale; dark mode remaps all
//! but the round button, which keeps its blue as the nav row's round buttons do.

use crate::raster::Insets;
use crate::shape::{CLEAR, Px, Stops, centre, draw, ellipse, mix, over, polygon, premul};
use crate::shape::{rounded, shares, stroke};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

/// The strip's height, its top line and the shine under it, and the row its glass steps at.
pub const STRIP_H: i32 = 62;
const STRIP_EDGE: Color = Color::rgb(0x8B, 0xA3, 0xBD);
const STRIP_SHINE: Color = Color::rgb(0xF5, 0xF9, 0xFD);
const STRIP_STEP: f64 = 31.0;
const STRIP_UPPER: [Color; 2] = [Color::rgb(0xDF, 0xEA, 0xF6), Color::rgb(0xD2, 0xE2, 0xF2)];
const STRIP_LOWER: [Color; 2] = [Color::rgb(0xC6, 0xD9, 0xEE), Color::rgb(0xCF, 0xDF, 0xF1)];

/// The pill: a capsule with a 1 px ring, a shine under its top and white over the band, more at
/// the top than the bottom.
pub const PILL_H: i32 = 31;
const PILL_END: i32 = 15;
const PILL_RING: (Color, u8) = (Color::rgb(0x55, 0x80, 0x9F), 0xD0);
const PILL_SHINE: u8 = 0x90;
const PILL_FILL: [u8; 2] = [0x60, 0x28];
const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);
const BLACK: Color = Color::rgb(0x00, 0x00, 0x00);

/// The Previous and Next halves: a 25 px capsule whose face is glossy over its upper half and
/// deeper under it, with a light row over its bottom line.
pub const STEP_H: i32 = 25;
const STEP_END: i32 = 12;
const STEP_SPLIT: f64 = 10.5;
const STEP_STATES: [State; 4] = [State::Normal, State::Hot, State::Pressed, State::Disabled];

/// One state of a half: its line (top, bottom), the upper face (top, bottom), the lower face
/// (top, bottom) and the light row over the bottom line.
struct StepInks {
    line: [Color; 2],
    upper: [Color; 2],
    lower: [Color; 2],
    foot: Color,
}

const STEP_REST: StepInks = StepInks {
    line: [Color::rgb(0x84, 0x9A, 0xA6), Color::rgb(0x34, 0x40, 0x4E)],
    upper: [Color::rgb(0xF3, 0xFA, 0xFD), Color::rgb(0x76, 0xA8, 0xC9)],
    lower: [Color::rgb(0x57, 0x83, 0xA0), Color::rgb(0x66, 0xA7, 0xD1)],
    foot: Color::rgb(0xA2, 0xC8, 0xE2),
};

const STEP_HOT: StepInks = StepInks {
    line: [Color::rgb(0x7A, 0x98, 0xB0), Color::rgb(0x2A, 0x3E, 0x58)],
    upper: [Color::rgb(0xF5, 0xFB, 0xFF), Color::rgb(0x8C, 0xC2, 0xE8)],
    lower: [Color::rgb(0x3F, 0x86, 0xC4), Color::rgb(0x5D, 0xB6, 0xF0)],
    foot: Color::rgb(0xB4, 0xDC, 0xF6),
};

const STEP_PRESSED: StepInks = StepInks {
    line: [Color::rgb(0x5E, 0x74, 0x84), Color::rgb(0x26, 0x30, 0x3C)],
    upper: [Color::rgb(0xC9, 0xDD, 0xEA), Color::rgb(0x5E, 0x8F, 0xB0)],
    lower: [Color::rgb(0x3B, 0x6A, 0x8C), Color::rgb(0x4D, 0x88, 0xB0)],
    foot: Color::rgb(0x7F, 0xA9, 0xC6),
};

const STEP_GREYED: StepInks = StepInks {
    line: [Color::rgb(0xA0, 0xAD, 0xB8), Color::rgb(0x7A, 0x87, 0x94)],
    upper: [Color::rgb(0xF2, 0xF5, 0xF7), Color::rgb(0xB4, 0xC3, 0xCF)],
    lower: [Color::rgb(0xA2, 0xB2, 0xBF), Color::rgb(0xAF, 0xC0, 0xCD)],
    foot: Color::rgb(0xC9, 0xD5, 0xDE),
};

/// The round Slide Show button: a 45 px glass ball in the nav row's family, a ring, a gloss over
/// its upper part breaking into a deep blue that lightens downwards, a glow along its lower rim,
/// and a play mark. Stops run over the ball's height, 0 to 1.
pub const ORB: i32 = 45;
const ORB_SPLIT: f64 = 0.44;
const ORB_RIM: f64 = 5.4;
const ORB_STATES: [State; 4] = [State::Normal, State::Hot, State::Pressed, State::Disabled];

struct OrbInks {
    ring: [Color; 2],
    upper: [(f64, Color); 3],
    lower: [(f64, Color); 4],
    rim: Option<Color>,
    mark: (Color, u8),
}

const ORB_REST: OrbInks = OrbInks {
    ring: [Color::rgb(0x4B, 0x62, 0x80), Color::rgb(0x07, 0x37, 0x88)],
    upper: [
        (0.04, Color::rgb(0xDC, 0xE8, 0xF5)),
        (0.2, Color::rgb(0xBD, 0xD4, 0xEC)),
        (0.42, Color::rgb(0x52, 0x82, 0xC2)),
    ],
    lower: [
        (0.46, Color::rgb(0x2F, 0x62, 0xAB)),
        (0.5, Color::rgb(0x01, 0x1B, 0x5B)),
        (0.72, Color::rgb(0x01, 0x53, 0xA0)),
        (0.92, Color::rgb(0x0A, 0x68, 0xB8)),
    ],
    rim: Some(Color::rgb(0x44, 0xA8, 0xEE)),
    mark: (WHITE, 0xFF),
};

const ORB_HOT: OrbInks = OrbInks {
    ring: [Color::rgb(0x4B, 0x62, 0x80), Color::rgb(0x0A, 0x3F, 0x94)],
    upper: [
        (0.04, Color::rgb(0xE2, 0xF0, 0xFB)),
        (0.2, Color::rgb(0xD0, 0xE7, 0xF7)),
        (0.42, Color::rgb(0x68, 0xA6, 0xE3)),
    ],
    lower: [
        (0.46, Color::rgb(0x2C, 0x6F, 0xC0)),
        (0.5, Color::rgb(0x01, 0x38, 0x88)),
        (0.72, Color::rgb(0x01, 0x78, 0xE2)),
        (0.92, Color::rgb(0x2A, 0x95, 0xF0)),
    ],
    rim: Some(Color::rgb(0x54, 0xC6, 0xFC)),
    mark: (WHITE, 0xFF),
};

const ORB_PRESSED: OrbInks = OrbInks {
    ring: [Color::rgb(0x3E, 0x52, 0x70), Color::rgb(0x06, 0x2C, 0x6E)],
    upper: [
        (0.04, Color::rgb(0xB5, 0xC4, 0xD4)),
        (0.2, Color::rgb(0x98, 0xAC, 0xC1)),
        (0.42, Color::rgb(0x4C, 0x68, 0x8F)),
    ],
    lower: [
        (0.46, Color::rgb(0x20, 0x40, 0x6E)),
        (0.5, Color::rgb(0x01, 0x07, 0x2E)),
        (0.72, Color::rgb(0x01, 0x53, 0x92)),
        (0.92, Color::rgb(0x0A, 0x5E, 0x9E)),
    ],
    rim: None,
    mark: (WHITE, 0xFF),
};

const ORB_GREYED: OrbInks = OrbInks {
    ring: [Color::rgb(0x50, 0x6A, 0x8C), Color::rgb(0x3E, 0x58, 0x78)],
    upper: [
        (0.04, Color::rgb(0xDC, 0xE5, 0xEE)),
        (0.16, Color::rgb(0xC7, 0xD6, 0xE3)),
        (0.42, Color::rgb(0x8F, 0xA4, 0xBD)),
    ],
    lower: [
        (0.46, Color::rgb(0x7D, 0x92, 0xAE)),
        (0.52, Color::rgb(0x62, 0x7C, 0x9E)),
        (0.72, Color::rgb(0x6F, 0x87, 0xA7)),
        (0.92, Color::rgb(0x82, 0x96, 0xB1)),
    ],
    rim: None,
    mark: (Color::rgb(0xE8, 0xED, 0xF2), 0xA0),
};

/// The play mark, design px over the ball's box, and how far its shadow drops.
const PLAY: [(f64, f64); 3] = [(18.0, 13.5), (31.5, 22.5), (18.0, 31.5)];
const MARK_SHADOW: u8 = 0x50;

/// The glyphs' box, their ink, the white halo that keeps them clear of the glass and Delete's
/// red. On the Previous and Next halves they are darker with a fainter halo; greyed, all take the
/// greyed ink.
pub const GLYPH: i32 = 16;
const GLYPH_INK: Color = Color::rgb(0x0E, 0x4F, 0xA8);
const STEP_INK: Color = Color::rgb(0x18, 0x38, 0x5E);
const STEP_HALO: u8 = 0x50;
const DELETE_INK: Color = Color::rgb(0xC4, 0x1A, 0x20);
const GREYED_INK: Color = Color::rgb(0x8D, 0x9A, 0xAB);
const HALO: (u8, u8) = (0xB0, 0x60);
const HALO_GROW: f64 = 2.0;

/// The ground behind a picture.
const GROUND: Color = Color::rgb(0xEE, 0xF3, 0xFA);

/// The strip's glyphs in their atlas order; `Part::PictureGlyph`'s frame `n` of a state is glyph
/// `n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    ZoomIn,
    ZoomOut,
    Fit,
    ActualSize,
    Previous,
    Next,
    RotateLeft,
    RotateRight,
    Delete,
}

impl Glyph {
    pub const ALL: [Glyph; 9] = [
        Glyph::ZoomIn,
        Glyph::ZoomOut,
        Glyph::Fit,
        Glyph::ActualSize,
        Glyph::Previous,
        Glyph::Next,
        Glyph::RotateLeft,
        Glyph::RotateRight,
        Glyph::Delete,
    ];

    pub fn index(self) -> usize {
        Glyph::ALL.iter().position(|&g| g == self).unwrap_or(0)
    }
}

const GLYPH_STATES: [State; 2] = [State::Normal, State::Disabled];

pub fn parts(d: i32) -> [(Part, PartImage); 6] {
    [
        (Part::PictureStrip, strip(d)),
        (Part::PicturePill, pill(d)),
        (Part::PictureStep, step(d)),
        (Part::SlideShow, orb(d)),
        (Part::PictureGlyph, glyphs(d)),
        (Part::PictureGround, ground(d)),
    ]
}

fn c(v: Color) -> Px {
    premul(v, 0xFF)
}

fn between(pair: [Color; 2], t: f64) -> Px {
    Stops(&[(0.0, c(pair[0])), (1.0, c(pair[1]))]).at(t.clamp(0.0, 1.0))
}

fn strip(d: i32) -> PartImage {
    let atlas = draw(1, STRIP_H, d, |_, y| {
        let row = centre(y as i32, d);
        match row.round() as i32 {
            0 => c(STRIP_EDGE),
            1 => c(STRIP_SHINE),
            _ if row < STRIP_STEP - 0.5 => between(STRIP_UPPER, (row - 2.0) / (STRIP_STEP - 3.0)),
            _ => between(
                STRIP_LOWER,
                (row - STRIP_STEP) / (f64::from(STRIP_H) - 1.0 - STRIP_STEP),
            ),
        }
    });
    PartImage::new(atlas, &[State::Normal], Layout::Vertical).at_scale(d)
}

/// A capsule `w` x `h` design px at `d`: its outline's and the inside's coverage of the pixel at
/// (`x`, `y`).
fn capsule(x: f64, y: f64, w: i32, h: i32, d: i32) -> (f64, f64) {
    let k = f64::from(d);
    let (w, h) = (f64::from(w), f64::from(h));
    let outer = rounded(x, y, w * k, h * k, h / 2.0 * k);
    let inner = rounded(
        x - k,
        y - k,
        (w - 2.0) * k,
        (h - 2.0) * k,
        (h / 2.0 - 1.0) * k,
    );
    (outer - inner, inner)
}

fn pill(d: i32) -> PartImage {
    let w = 2 * PILL_END + 1;
    let line = premul(PILL_RING.0, PILL_RING.1);
    let atlas = draw(w, PILL_H, d, |x, y| {
        let (ring, inside) = capsule(x, y, w, PILL_H, d);
        let row = centre(y as i32, d);
        let fill = if row.round() as i32 == 1 {
            premul(WHITE, PILL_SHINE)
        } else {
            let t = (row - 2.0) / f64::from(PILL_H - 4);
            let a =
                f64::from(PILL_FILL[0]) + (f64::from(PILL_FILL[1]) - f64::from(PILL_FILL[0])) * t;
            premul(WHITE, a.round().clamp(0.0, 255.0) as u8)
        };
        shares(&[(line, ring), (fill, inside)])
    });
    PartImage::new(atlas, &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(PILL_END, 0, PILL_END, 0))
        .at_scale(d)
}

fn step_inks(state: State) -> &'static StepInks {
    match state {
        State::Hot => &STEP_HOT,
        State::Pressed => &STEP_PRESSED,
        State::Disabled => &STEP_GREYED,
        _ => &STEP_REST,
    }
}

fn step(d: i32) -> PartImage {
    let w = 2 * STEP_END + 1;
    let fh = STEP_H * d;
    let atlas = draw(w, STEP_H * STEP_STATES.len() as i32, d, |x, y| {
        let i = (y as i32 / fh) as usize;
        let ink = step_inks(STEP_STATES[i]);
        let y = y - f64::from(i as i32 * fh);
        let (line, inside) = capsule(x, y, w, STEP_H, d);
        let row = centre(y as i32, d);
        let last = f64::from(STEP_H - 2);
        let face = if row.round() as i32 == STEP_H - 2 {
            c(ink.foot)
        } else if row < STEP_SPLIT {
            between(ink.upper, (row - 1.0) / (STEP_SPLIT - 1.5))
        } else {
            between(
                ink.lower,
                (row - STEP_SPLIT - 0.5) / (last - STEP_SPLIT - 1.5),
            )
        };
        let edge = between(ink.line, row / f64::from(STEP_H - 1));
        shares(&[(edge, line), (face, inside)])
    });
    PartImage::new(atlas, &STEP_STATES, Layout::Vertical)
        .sizing(Insets::new(STEP_END, 0, STEP_END, 0))
        .at_scale(d)
}

fn orb_inks(state: State) -> &'static OrbInks {
    match state {
        State::Hot => &ORB_HOT,
        State::Pressed => &ORB_PRESSED,
        State::Disabled => &ORB_GREYED,
        _ => &ORB_REST,
    }
}

fn orb(d: i32) -> PartImage {
    let k = f64::from(d);
    let fh = ORB * d;
    let size = f64::from(ORB);
    let r = size / 2.0;
    let scaled = |pts: &[(f64, f64)], dy: f64| -> Vec<(f64, f64)> {
        pts.iter().map(|&(x, y)| (x * k, (y + dy) * k)).collect()
    };
    let (mark, shadow) = (scaled(&PLAY, 0.0), scaled(&PLAY, 1.0));
    let atlas = draw(ORB, ORB * ORB_STATES.len() as i32, d, |x, y| {
        let i = (y as i32 / fh) as usize;
        let o = orb_inks(ORB_STATES[i]);
        let y = y - f64::from(i as i32 * fh);
        let outer = ellipse(x, y, r * k, r * k, r * k, r * k);
        if outer <= 0.0 {
            return CLEAR;
        }
        let inner = ellipse(x, y, r * k, r * k, (r - 1.0) * k, (r - 1.0) * k);
        let (cx, cy) = (centre(x as i32, d), centre(y as i32, d));
        let t = cy / (size - 1.0);
        let upper = o.upper.map(|(s, v)| (s, c(v)));
        let lower = o.lower.map(|(s, v)| (s, c(v)));
        let mut body = if t < ORB_SPLIT {
            Stops(&upper).at(t)
        } else {
            Stops(&lower).at(t)
        };
        if let Some(rim) = o.rim {
            let from_edge = r - 0.5 - (cx - (r - 0.5)).hypot(cy - (r - 0.5));
            let low = ((t - 0.52) / 0.32).clamp(0.0, 1.0);
            let near = (1.0 - from_edge / ORB_RIM).clamp(0.0, 1.0);
            body = mix(body, c(rim), low * near * 0.85);
        }
        let ring = between(o.ring, t);
        let ball = shares(&[(ring, outer - inner), (body, inner)]);
        let dark = crate::shape::scale(premul(BLACK, MARK_SHADOW), polygon(x, y, &shadow));
        let ink = crate::shape::scale(premul(o.mark.0, o.mark.1), polygon(x, y, &mark));
        over(ink, over(dark, ball))
    });
    let mut img = PartImage::new(atlas, &ORB_STATES, Layout::Vertical).at_scale(d);
    img.true_size = true;
    img
}

type Pt = (f64, f64);

/// A glyph's shape: strokes (points, width), filled polygons and rings (centre, radius, width).
struct Mark {
    lines: Vec<(Vec<Pt>, f64)>,
    solids: Vec<Vec<Pt>>,
    rings: Vec<(Pt, f64, f64)>,
}

impl Mark {
    /// The share of the device pixel at (`x`, `y`) the mark covers at `k` px per design px, every
    /// stroke and ring `grow` design px wider and every polygon outlined `grow` wide.
    fn cover(&self, x: f64, y: f64, k: f64, grow: f64) -> f64 {
        let at = |pts: &[Pt]| -> Vec<Pt> { pts.iter().map(|&(a, b)| (a * k, b * k)).collect() };
        let mut v: f64 = 0.0;
        for (pts, w) in &self.lines {
            v = v.max(stroke(x, y, &at(pts), (w + grow) * k));
        }
        for pts in &self.solids {
            v = v.max(polygon(x, y, &at(pts)));
            if grow > 0.0 {
                let mut ring = at(pts);
                ring.push(ring[0]);
                v = v.max(stroke(x, y, &ring, grow * k));
            }
        }
        for &((cx, cy), r, w) in &self.rings {
            let (o, i) = (r + (w + grow) / 2.0, r - (w + grow) / 2.0);
            let outer = ellipse(x, y, cx * k, cy * k, o * k, o * k);
            let inner = ellipse(x, y, cx * k, cy * k, i * k, i * k);
            v = v.max(outer - inner);
        }
        v.min(1.0)
    }
}

/// The magnifier: a ring and a handle to the lower right.
fn lens() -> Mark {
    Mark {
        lines: vec![(vec![(10.0, 10.0), (14.3, 14.3)], 2.6)],
        solids: Vec::new(),
        rings: vec![((6.5, 6.5), 4.4, 1.6)],
    }
}

/// An arc round (8, 8.5) of radius 5 from just right of its top, clockwise round to just left of
/// it, with its head at the end pointing on round; mirrored for the left turn.
fn turn(left: bool) -> Mark {
    let (cx, cy, r) = (8.0, 8.5, 5.0);
    let (from, to) = (-20.0_f64.to_radians(), 280.0_f64.to_radians());
    let flip = |(x, y): Pt| if left { (16.0 - x, y) } else { (x, y) };
    let arc: Vec<Pt> = (0..=24)
        .map(|i| from + (to - from) * f64::from(i) / 24.0)
        .map(|a| flip((cx + r * a.cos(), cy + r * a.sin())))
        .collect();
    let end = (cx + r * to.cos(), cy + r * to.sin());
    let (tx, ty) = (-to.sin(), to.cos());
    let (nx, ny) = (-ty, tx);
    let head = [
        (end.0 + tx * 2.6, end.1 + ty * 2.6),
        (end.0 - tx * 1.0 + nx * 2.8, end.1 - ty * 1.0 + ny * 2.8),
        (end.0 - tx * 1.0 - nx * 2.8, end.1 - ty * 1.0 - ny * 2.8),
    ]
    .map(flip);
    Mark {
        lines: vec![(arc, 1.8)],
        solids: vec![head.to_vec()],
        rings: Vec::new(),
    }
}

fn mark(g: Glyph) -> Mark {
    let lines = |lines: Vec<(Vec<Pt>, f64)>| Mark {
        lines,
        solids: Vec::new(),
        rings: Vec::new(),
    };
    match g {
        Glyph::ZoomIn => {
            let mut m = lens();
            m.lines.push((vec![(4.3, 6.5), (8.7, 6.5)], 1.4));
            m.lines.push((vec![(6.5, 4.3), (6.5, 8.7)], 1.4));
            m
        }
        Glyph::ZoomOut => {
            let mut m = lens();
            m.lines.push((vec![(4.3, 6.5), (8.7, 6.5)], 1.4));
            m
        }
        Glyph::Fit => {
            let w = 1.6;
            let mut m = lines(vec![
                (vec![(2.0, 6.0), (2.0, 3.0), (5.0, 3.0)], w),
                (vec![(11.0, 3.0), (14.0, 3.0), (14.0, 6.0)], w),
                (vec![(2.0, 10.0), (2.0, 13.0), (5.0, 13.0)], w),
                (vec![(11.0, 13.0), (14.0, 13.0), (14.0, 10.0)], w),
            ]);
            m.solids
                .push(vec![(5.5, 6.0), (10.5, 6.0), (10.5, 10.0), (5.5, 10.0)]);
            m
        }
        Glyph::ActualSize => {
            let one = |x: f64| (vec![(x - 1.6, 5.2), (x, 3.5), (x, 13.0)], 1.6);
            let mut m = lines(vec![one(4.5), one(13.0)]);
            m.rings.push(((8.5, 6.5), 0.5, 1.0));
            m.rings.push(((8.5, 11.5), 0.5, 1.0));
            m
        }
        Glyph::Previous | Glyph::Next => {
            let flip = |(x, y): Pt| {
                if g == Glyph::Next {
                    (16.0 - x, y)
                } else {
                    (x, y)
                }
            };
            Mark {
                lines: vec![(vec![flip((3.5, 4.0)), flip((3.5, 12.0))], 2.0)],
                solids: vec![[(12.5, 3.5), (5.5, 8.0), (12.5, 12.5)].map(flip).to_vec()],
                rings: Vec::new(),
            }
        }
        Glyph::RotateLeft => turn(true),
        Glyph::RotateRight => turn(false),
        Glyph::Delete => lines(vec![
            (vec![(4.0, 4.0), (12.0, 12.0)], 2.2),
            (vec![(12.0, 4.0), (4.0, 12.0)], 2.2),
        ]),
    }
}

/// A glyph's ink and its halo's alpha.
fn glyph_ink(g: Glyph, state: State) -> (Color, u8) {
    match (state, g) {
        (State::Disabled, _) => (GREYED_INK, HALO.1),
        (_, Glyph::Delete) => (DELETE_INK, HALO.0),
        (_, Glyph::Previous | Glyph::Next) => (STEP_INK, STEP_HALO),
        _ => (GLYPH_INK, HALO.0),
    }
}

fn glyphs(d: i32) -> PartImage {
    let k = f64::from(d);
    let fh = GLYPH * d;
    let frames: Vec<(Glyph, State)> = Glyph::ALL
        .iter()
        .flat_map(|&g| GLYPH_STATES.map(|s| (g, s)))
        .collect();
    let marks: Vec<Mark> = Glyph::ALL.iter().map(|&g| mark(g)).collect();
    let atlas = draw(GLYPH, GLYPH * frames.len() as i32, d, |x, y| {
        let i = (y as i32 / fh) as usize;
        let (g, state) = frames[i];
        let m = &marks[g.index()];
        let y = y - f64::from(i as i32 * fh);
        let (ink, halo) = glyph_ink(g, state);
        let glow = crate::shape::scale(premul(WHITE, halo), m.cover(x, y, k, HALO_GROW));
        over(crate::shape::scale(c(ink), m.cover(x, y, k, 0.0)), glow)
    });
    let states: Vec<State> = frames.iter().map(|&(_, s)| s).collect();
    let mut img = PartImage::new(atlas, &states, Layout::Vertical).at_scale(d);
    img.true_size = true;
    img
}

fn ground(d: i32) -> PartImage {
    PartImage::new(
        draw(1, 1, d, |_, _| c(GROUND)),
        &[State::Normal],
        Layout::Vertical,
    )
    .at_scale(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::{Mode, Settings, style};
    use crate::raster::{Canvas, Rect};

    fn frame_nth(part: Part, mode: Mode, state: State, n: usize, d: i32) -> Canvas {
        let st = style(&Settings {
            mode,
            ..Settings::default()
        })
        .at_scale(d);
        let img = st.part(part).expect("the part is built");
        let r = img.frame_nth(state, n);
        let mut c = Canvas::new(r.width as u32, r.height as u32);
        for y in 0..r.height {
            for x in 0..r.width {
                c.put_raw(x, y, img.atlas.get(r.x + x, r.y + y));
            }
        }
        c
    }

    fn frame(part: Part, mode: Mode, state: State, d: i32) -> Canvas {
        frame_nth(part, mode, state, 0, d)
    }

    const PARTS: [(Part, &[State]); 5] = [
        (Part::PictureStrip, &[State::Normal]),
        (Part::PicturePill, &[State::Normal]),
        (Part::PictureStep, &STEP_STATES),
        (Part::SlideShow, &ORB_STATES),
        (Part::PictureGround, &[State::Normal]),
    ];

    #[test]
    fn picture_strip_parts_pin_per_state_in_light_and_dark_at_scale_1_and_2() {
        let mut got = Vec::new();
        for mode in Mode::ALL {
            for d in [1, 2] {
                for (part, states) in PARTS {
                    for &state in states {
                        let h = crate::pins::fnv(&frame(part, mode, state, d));
                        got.push((format!("{part:?} {state:?} {mode:?} {d}"), h));
                    }
                }
                for g in Glyph::ALL {
                    for state in GLYPH_STATES {
                        let c = frame_nth(Part::PictureGlyph, mode, state, g.index(), d);
                        let h = crate::pins::fnv(&c);
                        got.push((format!("{g:?} {state:?} {mode:?} {d}"), h));
                    }
                }
            }
        }
        crate::pins::check("glass/picturebar", &got);
    }

    #[test]
    fn the_strip_opens_with_a_line_and_a_shine_and_steps_at_its_middle() {
        let s = frame(Part::PictureStrip, Mode::Light, State::Normal, 1);
        assert_eq!((s.width, s.height), (1, STRIP_H as u32));
        assert_eq!(s.get(0, 0), 0xFF8B_A3BD, "the top line");
        assert_eq!(s.get(0, 1), 0xFFF5_F9FD, "the shine");
        let blue = |p: u32| p & 0xFF;
        assert!(
            blue(s.get(0, 30)) > blue(s.get(0, 31)),
            "the glass steps down at row 31"
        );
    }

    #[test]
    fn the_round_button_has_clear_corners_a_white_mark_and_states_apart() {
        for d in [1, 2] {
            let rest = frame(Part::SlideShow, Mode::Light, State::Normal, d);
            assert_eq!(
                (rest.width, rest.height),
                ((ORB * d) as u32, (ORB * d) as u32)
            );
            let e = ORB * d - 1;
            for (x, y) in [(0, 0), (e, 0), (0, e), (e, e)] {
                assert_eq!(rest.get(x, y) >> 24, 0, "a clear corner at {d}");
            }
            let mid = rest.get(24 * d, 22 * d);
            assert!(mid & 0xFF > 0xE0, "the play mark is white: {mid:08x}");
            let edge = (0..ORB * d)
                .map(|x| rest.get(x, 4 * d) >> 24)
                .filter(|&a| a > 0 && a < 0xFF)
                .count();
            if d == 2 {
                assert!(edge >= 2, "the ball's edge is smooth at scale 2");
            }
        }
        let frames: Vec<Vec<u32>> = ORB_STATES
            .iter()
            .map(|&s| frame(Part::SlideShow, Mode::Light, s, 1).pixels)
            .collect();
        for (i, a) in frames.iter().enumerate() {
            for b in &frames[i + 1..] {
                assert_ne!(a, b, "each state of the round button differs");
            }
        }
    }

    #[test]
    fn dark_mode_keeps_the_round_button_and_darkens_the_strip() {
        let light = frame(Part::SlideShow, Mode::Light, State::Normal, 1);
        let dark = frame(Part::SlideShow, Mode::Dark, State::Normal, 1);
        assert_eq!(light.pixels, dark.pixels, "the round button keeps its blue");
        let sum = |p: u32| (p & 0xFF) + (p >> 8 & 0xFF) + (p >> 16 & 0xFF);
        let strip = |m| frame(Part::PictureStrip, m, State::Normal, 1).get(0, 20);
        assert!(sum(strip(Mode::Dark)) < sum(strip(Mode::Light)) / 2);
        let ground = |m| frame(Part::PictureGround, m, State::Normal, 1).get(0, 0);
        assert_eq!(ground(Mode::Light), 0xFFEE_F3FA, "a pale ground");
        assert!(
            sum(ground(Mode::Dark)) < 0x180,
            "a dark ground in dark mode"
        );
    }

    #[test]
    fn each_glyph_differs_and_greys_and_delete_is_red() {
        let all: Vec<Vec<u32>> = Glyph::ALL
            .iter()
            .map(|g| frame_nth(Part::PictureGlyph, Mode::Light, State::Normal, g.index(), 1).pixels)
            .collect();
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(a, b, "glyph {:?} is its own", Glyph::ALL[i]);
            }
            let greyed = frame_nth(Part::PictureGlyph, Mode::Light, State::Disabled, i, 1).pixels;
            assert_ne!(a, &greyed, "{:?} greys", Glyph::ALL[i]);
        }
        let x = frame_nth(Part::PictureGlyph, Mode::Light, State::Normal, 8, 1);
        let p = x.get(8, 8);
        assert!(
            (p >> 16 & 0xFF) > (p & 0xFF) + 0x60,
            "Delete's cross is red: {p:08x}"
        );
    }

    #[test]
    fn nine_grid_insets_double_exactly_at_scale_2() {
        let one = style(&Settings::default());
        let two = one.at_scale(2);
        for (part, _) in PARTS {
            let (a, b) = (one.part(part).unwrap(), two.part(part).unwrap());
            assert_eq!(b.scale, 2, "{part:?}");
            assert_eq!(
                (b.atlas.width, b.atlas.height),
                (2 * a.atlas.width, 2 * a.atlas.height),
                "{part:?}"
            );
            assert_eq!(a.sizing, b.sizing, "{part:?}: design insets");
        }
        let mut c = Canvas::new(120, PILL_H as u32);
        one.draw(
            &mut c,
            Rect::new(0, 0, 120, PILL_H),
            Part::PicturePill,
            State::Normal,
            1,
        );
        assert_eq!(c.get(0, 0) >> 24, 0, "a wide pill keeps its round ends");
        assert!(c.get(60, 0) >> 24 > 0x80, "and its top line");
    }
}
