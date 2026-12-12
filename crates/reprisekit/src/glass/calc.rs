//! Glass's calculator parts, drawn from shapes at the style's scale: the window face, the display
//! and the keys in their three tints.
//!
//! The face fades from a pale blue at the top to a deeper one [`FACE_RAMP`] rows down and stays
//! there. The display is a rounded frame with a white inner line round a fill that lightens from
//! its top to its bottom and towards its sides. A key is a rounded frame with a pale inner line
//! round two halves: digits are near white, operators and functions shade a white upper half
//! into a tinted lower one, memory keys are tinted throughout. Hot and held keys all take the
//! push button's blue.

use super::sheet::{Inks, Shade};
use crate::raster::{Canvas, Insets};
use crate::shape::{Px, Stops, draw, mix, premul, ringed};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

const fn rgb(v: u32) -> Color {
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const FACE_TOP: Color = rgb(0xEDF4FC);
const FACE: Color = rgb(0xD9E4F1);
/// Rows the face takes to fade from [`FACE_TOP`] to [`FACE`].
const FACE_RAMP: i32 = 78;

const DISPLAY_SIDE: i32 = 24;
const DISPLAY_W: i32 = 2 * DISPLAY_SIDE + 1;
const DISPLAY_H: i32 = 52;
const DISPLAY_RADIUS: f64 = 2.0;
const DISPLAY_BORDER: Color = rgb(0x8E9CAD);
const WHITE: Color = rgb(0xFFFFFF);
/// The display's fill down its rows.
const DISPLAY_FILL: [(f64, Color); 6] = [
    (2.0, rgb(0xE5EEFB)),
    (10.0, rgb(0xE5EFFA)),
    (20.0, rgb(0xEDF4FC)),
    (30.0, rgb(0xF7FAFE)),
    (40.0, rgb(0xFDFEFF)),
    (47.0, WHITE),
];
/// How much white the display's sides gain at their inner line, fading out over [`DISPLAY_SIDE`].
const DISPLAY_SHEEN: f64 = 0.6;

const KEY_SIDE: i32 = 3;
const KEY_W: i32 = 2 * KEY_SIDE + 1;
const KEY_H: i32 = 28;
pub(super) const KEY_RADIUS: f64 = 2.0;
/// The upper half's rows; the lower half runs from the next to [`KEY_LAST`].
const KEY_UPPER: (f64, f64) = (2.0, 13.0);
const KEY_LAST: f64 = 25.0;
const KEY_BORDER: Color = rgb(0x8797AA);

const DIGIT: Inks = Inks {
    border: KEY_BORDER,
    line_top: rgb(0xF7FBFF),
    line_upper: (rgb(0xF7FBFF), rgb(0xF2F6FA)),
    line_lower: (rgb(0xF1F5F9), rgb(0xF1F6FB)),
    line_bottom: rgb(0xF7FDFF),
    upper: (rgb(0xF7FBFF), rgb(0xEDF3F8)),
    lower: (rgb(0xE7EDF5), rgb(0xEEF6FB)),
};

const OPERATOR: Inks = Inks {
    border: KEY_BORDER,
    line_top: rgb(0xF6FAFE),
    line_upper: (rgb(0xF6FAFE), rgb(0xF1F5F9)),
    line_lower: (rgb(0xF1F5F9), rgb(0xF1F5F9)),
    line_bottom: rgb(0xFEFFFF),
    upper: (rgb(0xF0F6FB), rgb(0xE2EAF3)),
    lower: (rgb(0xD5E0ED), rgb(0xD7E2EF)),
};

const MEMORY: Inks = Inks {
    border: KEY_BORDER,
    line_top: rgb(0xF1F5F9),
    line_upper: (rgb(0xF1F5F9), rgb(0xF1F5F9)),
    line_lower: (rgb(0xF1F5F9), rgb(0xF1F5F9)),
    line_bottom: rgb(0xFEFFFF),
    upper: (rgb(0xD4E0ED), rgb(0xD4E0ED)),
    lower: (rgb(0xD5E0ED), rgb(0xD7E2EF)),
};

/// A key's label: navy on the light keys; dark Glass keeps its light button text.
const KEY_INK: Color = rgb(0x1E395B);

pub fn key_ink(mode: super::Mode) -> Color {
    match mode {
        super::Mode::Light => KEY_INK,
        super::Mode::Dark => super::DARK_TEXT,
    }
}

const KEY_STATES: [State; 4] = [State::Normal, State::Hot, State::Pressed, State::Disabled];

pub const PARTS: [Part; 5] = [
    Part::CalcFace,
    Part::CalcDisplay,
    Part::CalcDigit,
    Part::CalcOperator,
    Part::CalcMemory,
];

pub fn parts(d: i32) -> [(Part, PartImage); 5] {
    let face = PartImage::new(face(d), &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(0, FACE_RAMP, 0, 0))
        .at_scale(d);
    let display = PartImage::new(display(d), &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(DISPLAY_SIDE, 3, DISPLAY_SIDE, 3))
        .at_scale(d);
    let key = |rest: &Inks| {
        let frames = [
            rest,
            &super::sheet::HOT,
            &super::sheet::PRESSED,
            &super::sheet::DISABLED,
        ];
        let mut atlas = Canvas::new((KEY_W * d) as u32, (KEY_H * d * 4) as u32);
        for (i, inks) in frames.into_iter().enumerate() {
            atlas.blit_over(0, i as i32 * KEY_H * d, &key(inks, d));
        }
        PartImage::new(atlas, &KEY_STATES, Layout::Vertical)
            .sizing(Insets::new(KEY_SIDE, 3, KEY_SIDE, 3))
            .content(Insets::new(2, 1, 2, 0))
            .at_scale(d)
    };
    [
        (Part::CalcFace, face),
        (Part::CalcDisplay, display),
        (Part::CalcDigit, key(&DIGIT)),
        (Part::CalcOperator, key(&OPERATOR)),
        (Part::CalcMemory, key(&MEMORY)),
    ]
}

fn solid(c: Color) -> Px {
    premul(c, 255)
}

fn shade(s: Shade, t: f64) -> Px {
    Stops(&[(0.0, solid(s.0)), (1.0, solid(s.1))]).at(t)
}

fn face(d: i32) -> Canvas {
    let stops = [(0.0, solid(FACE_TOP)), (f64::from(FACE_RAMP), solid(FACE))];
    draw(1, FACE_RAMP + 1, d, |_, y| {
        Stops(&stops).at(crate::shape::centre(y as i32, d))
    })
}

fn display(d: i32) -> Canvas {
    let fill = DISPLAY_FILL.map(|(at, c)| (at, solid(c)));
    let w = f64::from(DISPLAY_W);
    let px = ringed(
        DISPLAY_W,
        DISPLAY_H,
        DISPLAY_RADIUS,
        2,
        d,
        |x, y, ring| match ring {
            0 => solid(DISPLAY_BORDER),
            1 => solid(WHITE),
            _ => {
                let from_side = (x - 1.5).min(w - 2.5 - x).max(0.0);
                let k = (1.0 - from_side / f64::from(DISPLAY_SIDE)).max(0.0);
                mix(Stops(&fill).at(y), solid(WHITE), DISPLAY_SHEEN * k * k)
            }
        },
    );
    canvas(DISPLAY_W, DISPLAY_H, d, &px)
}

fn halves(upper: Shade, lower: Shade, y: f64) -> Px {
    let (top, bottom) = KEY_UPPER;
    if y < bottom + 0.5 {
        shade(upper, (y - top) / (bottom - top))
    } else {
        shade(lower, (y - bottom - 1.0) / (KEY_LAST - bottom - 1.0))
    }
}

fn key(i: &Inks, d: i32) -> Canvas {
    let px = ringed(KEY_W, KEY_H, KEY_RADIUS, 2, d, |_, y, ring| match ring {
        0 => solid(i.border),
        1 if y < 1.5 => solid(i.line_top),
        1 if y > KEY_LAST + 0.5 => solid(i.line_bottom),
        1 => halves(i.line_upper, i.line_lower, y),
        _ => halves(i.upper, i.lower, y),
    });
    canvas(KEY_W, KEY_H, d, &px)
}

/// The `w` x `h` design px image at `d` whose device pixels are `px`, row by row.
fn canvas(w: i32, h: i32, d: i32, px: &[Px]) -> Canvas {
    let row = w * d;
    draw(w, h, d, |x, y| px[(y as i32 * row + x as i32) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::{Mode, Settings, style};
    use crate::raster::Rect;

    const KEYS: [Part; 3] = [Part::CalcDigit, Part::CalcOperator, Part::CalcMemory];

    fn frame(mode: Mode, part: Part, state: State, d: i32) -> Canvas {
        let st = style(&Settings {
            mode,
            ..Settings::default()
        })
        .at_scale(d);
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

    fn fnv(c: &Canvas) -> u64 {
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for v in [c.width, c.height]
            .into_iter()
            .chain(c.pixels.iter().copied())
        {
            for b in v.to_le_bytes() {
                h = (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3);
            }
        }
        h
    }

    #[test]
    fn calculator_parts_pin_at_scale_1_and_2() {
        let mut got = Vec::new();
        for mode in [Mode::Light, Mode::Dark] {
            for d in [1, 2] {
                for part in [Part::CalcFace, Part::CalcDisplay] {
                    let h = fnv(&frame(mode, part, State::Normal, d));
                    got.push((format!("{mode:?} {part:?} {d}"), h));
                }
                for part in KEYS {
                    for state in KEY_STATES {
                        let h = fnv(&frame(mode, part, state, d));
                        got.push((format!("{mode:?} {part:?} {state:?} {d}"), h));
                    }
                }
            }
        }
        crate::pins::check("glass/calc", &got);
    }

    #[test]
    fn a_keys_corners_are_clear_and_its_states_and_tints_differ() {
        for mode in [Mode::Light, Mode::Dark] {
            for d in [1, 2] {
                let (w, h) = (KEY_W * d, KEY_H * d);
                let mut seen = Vec::new();
                for part in KEYS {
                    for state in KEY_STATES {
                        let c = frame(mode, part, state, d);
                        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
                            assert!(
                                c.get(x, y) >> 24 < 0x80,
                                "{part:?} {state:?} at {d}: corner"
                            );
                        }
                        assert_eq!(
                            c.get(w / 2, h / 2) >> 24,
                            0xFF,
                            "{part:?} {state:?}: solid face"
                        );
                        seen.push(c);
                    }
                }
                let n = seen.len();
                seen.dedup();
                assert_eq!(
                    seen.len(),
                    n,
                    "{mode:?} at {d}: every tint and state differs"
                );
            }
        }
    }

    #[test]
    fn digits_are_the_lightest_keys_and_memory_keys_the_most_tinted() {
        let mid = |part| {
            let c = frame(Mode::Light, part, State::Normal, 1);
            let lower = c.get(KEY_SIDE, KEY_H - 6);
            (lower >> 16 & 0xFF, lower >> 24)
        };
        let (digit, operator) = (mid(Part::CalcDigit), mid(Part::CalcOperator));
        assert!(digit.0 > operator.0, "{digit:?} over {operator:?}");
        let upper = |part| frame(Mode::Light, part, State::Normal, 1).get(KEY_SIDE, 4) >> 16 & 0xFF;
        assert!(
            upper(Part::CalcOperator) > upper(Part::CalcMemory),
            "an operator's upper half is whiter than a memory key's"
        );
    }

    #[test]
    fn curved_edges_are_smooth_at_scale_2() {
        for part in [Part::CalcDisplay, Part::CalcDigit] {
            let c = frame(Mode::Light, part, State::Normal, 2);
            let partial = (0..4)
                .flat_map(|y| (0..4).map(move |x| (x, y)))
                .filter(|&(x, y)| (1..0xFF).contains(&(c.get(x, y) >> 24)))
                .count();
            assert!(
                partial >= 2,
                "{part:?}: {partial} partial-alpha corner pixels"
            );
        }
    }

    #[test]
    fn the_parts_double_at_scale_2_with_the_same_grid() {
        let one = style(&Settings::default());
        let two = one.at_scale(2);
        for part in PARTS {
            let (a, b) = (one.part(part).unwrap(), two.part(part).unwrap());
            assert_eq!(b.scale, 2);
            assert_eq!(
                (b.atlas.width, b.atlas.height),
                (2 * a.atlas.width, 2 * a.atlas.height),
                "{part:?}"
            );
            assert_eq!(a.sizing, b.sizing, "{part:?}: design insets");
            assert_eq!(a.content, b.content, "{part:?}: design content");
        }
    }

    #[test]
    fn the_face_fades_down_its_band_and_holds_below() {
        let st = style(&Settings::default());
        let mut c = Canvas::new(4, 200);
        st.draw(
            &mut c,
            Rect::new(0, 0, 4, 200),
            Part::CalcFace,
            State::Normal,
            1,
        );
        assert_eq!(c.get(1, 0), FACE_TOP.argb(), "the top is EDF4FC");
        assert_eq!(c.get(1, FACE_RAMP), FACE.argb(), "the band ends on D9E4F1");
        assert_eq!(c.get(3, 199), FACE.argb(), "below the band stays D9E4F1");
        assert!(c.get(1, 40) != c.get(1, 0) && c.get(1, 40) != c.get(1, FACE_RAMP));
    }
}
