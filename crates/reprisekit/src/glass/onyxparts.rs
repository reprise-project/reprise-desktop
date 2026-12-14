//! Onyx's faces for the parts programs draw ([`super::Style::Onyx`]): item boxes in pale cyan
//! with a deeper cyan outline (a greyed box when the list loses the focus), a settings page's
//! side pane shading from blue at its top to green at its foot under white task links with a
//! bullet before the open page, and a silver menu bar whose titles light in the item boxes' cyan.
//!
//! Dark mode keeps the pane's hues, deeper, takes cyan boxes of its own and remaps the menu bar
//! as dark Glass remaps its control art ([`dark`]).

use super::items::{self, Boxes};
use super::menus::{self, BarInks, Title};
use super::panel::{Fade, LightBox};
use super::{Mode, Settings, dark};
use crate::style::{PageInks, PaneText, Part, PartImage};
use crate::theme::Color;

const HOT: LightBox = items::opaque(0xB3E4F9, (0xF0F7FB, 0xE3F3FC), (0xE5F3FA, 0xD0ECFC));
const SELECTED: LightBox = items::opaque(0x99DEFD, (0xF6FBFD, 0xE7F5FD), (0xF1F8FD, 0xD5EFFC));
const SELECTED_HOT: LightBox = items::opaque(0x84D4F8, (0xEEF7FC, 0xDCF0FB), (0xE2F3FC, 0xC2E6FA));
const SELECTED_DIM: LightBox = items::opaque(0xD9D9D9, (0xFAFAFB, 0xF0F0F0), (0xF8F8F8, 0xE5E5E5));
const PRESSED: LightBox = items::opaque(0x7ECCF3, (0xE2EFF7, 0xCAE8F9), (0xCEE8F5, 0xAADAF9));
const FOCUS: LightBox = LightBox {
    outline: (Color::rgb(0x7E, 0xCC, 0xF3), 255),
    line: Some((
        (Color::rgb(0xFF, 0xFF, 0xFF), 128),
        (Color::rgb(0xFF, 0xFF, 0xFF), 128),
    )),
    fill: (
        (Color::rgb(0xFF, 0xFF, 0xFF), 0),
        (Color::rgb(0xFF, 0xFF, 0xFF), 0),
    ),
    radius: 3.0,
    fade: Fade::Ring,
};

/// Dark mode's boxes: a lit row a little lighter than the places', each selection deeper cyan
/// than the last.
const DARK_HOT: LightBox = items::opaque(0x4A7487, (0x3E474D, 0x373F45), (0x394248, 0x333B41));
const DARK_ROW_HOT: LightBox = items::opaque(0x52798C, (0x485157, 0x41494F), (0x414A50, 0x3B444A));
const DARK_SELECTED: LightBox = items::opaque(0x2F9AC9, (0x25506A, 0x1F465D), (0x214B63, 0x1A3F55));
const DARK_SELECTED_HOT: LightBox =
    items::opaque(0x52B8E6, (0x2F6383, 0x285875), (0x2A5D7C, 0x23516D));
/// The focus alone: [`DARK_SELECTED_HOT`]'s outline round a faint line, nothing inside.
const DARK_FOCUS: LightBox = LightBox {
    outline: (Color::rgb(0x52, 0xB8, 0xE6), 255),
    line: Some((
        (Color::rgb(0xFF, 0xFF, 0xFF), 24),
        (Color::rgb(0xFF, 0xFF, 0xFF), 24),
    )),
    ..FOCUS
};

const BOXES: Boxes = Boxes {
    hot: HOT,
    row_hot: HOT,
    selected: SELECTED,
    selected_hot: SELECTED_HOT,
    selected_dim: SELECTED_DIM,
    focus: FOCUS,
    pressed: PRESSED,
    remap_held: false,
};

const DARK_BOXES: Boxes = Boxes {
    hot: DARK_HOT,
    row_hot: DARK_ROW_HOT,
    selected: DARK_SELECTED,
    selected_hot: DARK_SELECTED_HOT,
    selected_dim: items::DARK_SELECTED_DIM,
    focus: DARK_FOCUS,
    pressed: PRESSED,
    remap_held: true,
};

fn boxes(mode: Mode) -> &'static Boxes {
    match mode {
        Mode::Light => &BOXES,
        Mode::Dark => &DARK_BOXES,
    }
}

/// The side pane's ground at [`crate::style::PANE_AT`]: blue at its top, green at its foot.
const PANE: [Color; 4] = [
    Color::rgb(0x41, 0x6F, 0xA5),
    Color::rgb(0x47, 0x7A, 0x9D),
    Color::rgb(0x5A, 0x9A, 0x84),
    Color::rgb(0x6B, 0xB8, 0x6E),
];
/// Dark mode's pane: the same hues at this share of black.
const DARK_PANE_SHADE: f64 = 0.45;
const TASK: Color = Color::rgb(0xFF, 0xFF, 0xFF);
const PANE_TEXT: PaneText = PaneText {
    label: Color::rgb(0xFF, 0xFF, 0xFF),
    task_hot: Color::rgb(0xD9, 0xF3, 0xF3),
    greyed: Color::rgb(0xA8, 0xC3, 0xD8),
};
/// Secondary text under a link or in a list.
const DETAIL: Color = Color::rgb(0x8B, 0x8B, 0x8B);

fn shaded(c: Color, k: f64) -> Color {
    let f = |v: u8| (f64::from(v) * (1.0 - k)).round() as u8;
    Color::rgb(f(c.r), f(c.g), f(c.b))
}

/// Onyx's page inks: Glass's for the content but its detail, and a deep pane of its own.
pub fn page_inks(mode: Mode) -> PageInks {
    let glass = super::page::inks(mode);
    let (pane, detail) = match mode {
        Mode::Light => (PANE, DETAIL),
        Mode::Dark => (
            PANE.map(|c| shaded(c, DARK_PANE_SHADE)),
            dark::remap_color(DETAIL),
        ),
    };
    PageInks {
        detail,
        task: TASK,
        pane,
        pane_text: Some(PANE_TEXT),
        ..glass
    }
}

/// The menu bar: silver, a white upper half stepping to a grey lower one.
const BAR: BarInks = BarInks {
    face: [
        (0.0, 0xFFFFFF),
        (1.0, 0xFDFDFD),
        (2.0, 0xF8F9FA),
        (6.5, 0xEEF0F2),
        (6.5, 0xE4E7EA),
        (8.0, 0xE4E7EA),
        (17.0, 0xEDEFF2),
    ],
    line: 0xB9C0C6,
    under: 0xF0F0F0,
};

/// A title under the pointer stands in [`HOT`]'s colours, an open one in [`PRESSED`]'s.
const TITLE_HOT: Title = Title {
    outline: [
        (0.0, 0xB3E4F9),
        (4.0, 0xB3E4F9),
        (8.0, 0xB3E4F9),
        (12.0, 0xB3E4F9),
        (17.0, 0xB3E4F9),
    ],
    line: [
        (1.0, 0xF0F7FB),
        (4.0, 0xEEF6FB),
        (8.0, 0xEAF5FB),
        (12.0, 0xE6F4FC),
        (16.0, 0xE3F3FC),
    ],
    fill: [
        (2.0, 0xE5F3FA),
        (5.0, 0xE0F1FA),
        (8.5, 0xDAEFFB),
        (12.0, 0xD5EEFB),
        (15.0, 0xD0ECFC),
    ],
    shadow: 0.0,
};

const TITLE_OPEN: Title = Title {
    outline: [
        (0.0, 0x7ECCF3),
        (4.0, 0x7ECCF3),
        (8.0, 0x7ECCF3),
        (12.0, 0x7ECCF3),
        (17.0, 0x7ECCF3),
    ],
    line: [
        (1.0, 0xE2EFF7),
        (4.0, 0xDCEDF8),
        (8.0, 0xD4EBF8),
        (12.0, 0xCFE9F9),
        (16.0, 0xCAE8F9),
    ],
    fill: [
        (2.0, 0xCEE8F5),
        (5.0, 0xC4E4F6),
        (8.5, 0xBAE0F7),
        (12.0, 0xB2DDF8),
        (15.0, 0xAADAF9),
    ],
    shadow: 0.2,
};

fn menu_bar(mode: Mode, d: i32) -> [(Part, PartImage); 2] {
    menus::bar_parts(&BAR, [&TITLE_HOT, &TITLE_OPEN], d).map(|(part, img)| match mode {
        Mode::Dark => (part, dark::remap_part(img)),
        Mode::Light => (part, img),
    })
}

/// `st` with Onyx's item boxes, page inks and menu bar, painted at `d`.
pub(super) fn restyle(st: crate::style::Style, s: &Settings, d: i32) -> crate::style::Style {
    let mode = s.mode;
    let [bar, title] = [0, 1].map(|i| move || menu_bar(mode, d)[i].1.clone());
    st.with_painted(Part::ListItem, move || boxes(mode).items(d))
        .with_painted(Part::PlacesTile, move || boxes(mode).tiles(d))
        .with_painted(Part::MenuBar, bar)
        .with_painted(Part::MenuBarItem, title)
        .with_page(page_inks(mode))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::{Style, style};
    use crate::pins::fnv;
    use crate::raster::Canvas;
    use crate::style::State;

    fn settings(style: Style, mode: Mode) -> Settings {
        Settings {
            style,
            mode,
            ..Settings::default()
        }
    }

    fn frame_of(s: &Settings, part: Part, state: State, d: i32) -> Canvas {
        let st = style(s).at_scale(d);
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

    fn frame(mode: Mode, part: Part, state: State, d: i32) -> Canvas {
        frame_of(&settings(Style::Onyx, mode), part, state, d)
    }

    const ITEM_STATES: [State; 5] = [
        State::Hot,
        State::Checked,
        State::CheckedHot,
        State::Inactive,
        State::Focused,
    ];
    const PARTS: [(Part, &[State]); 4] = [
        (Part::ListItem, &ITEM_STATES),
        (
            Part::PlacesTile,
            &[
                State::Hot,
                State::Checked,
                State::CheckedHot,
                State::Pressed,
            ],
        ),
        (Part::MenuBar, &[State::Normal]),
        (Part::MenuBarItem, &[State::Hot, State::Pressed]),
    ];

    #[test]
    fn onyx_program_parts_pin_per_state_mode_and_scale() {
        let mut got = Vec::new();
        for mode in Mode::ALL {
            for (part, states) in PARTS {
                for &state in states {
                    for d in [1, 2] {
                        let key = format!("{mode:?} {part:?} {state:?} @{d}");
                        got.push((key, fnv(&frame(mode, part, state, d))));
                    }
                }
            }
        }
        crate::pins::check("glass/onyxparts", &got);
    }

    #[test]
    fn glass_keeps_its_own_program_parts() {
        for mode in Mode::ALL {
            for (part, states) in PARTS {
                for &state in states {
                    let glass = frame_of(&settings(Style::Glass, mode), part, state, 1);
                    let onyx = frame(mode, part, state, 1);
                    let shared = mode == Mode::Dark && state == State::Inactive;
                    assert_eq!(
                        fnv(&glass) == fnv(&onyx),
                        shared,
                        "{mode:?} {part:?} {state:?} is Onyx's own but the dark dim box"
                    );
                }
            }
            let glass = style(&settings(Style::Glass, mode)).page.unwrap();
            assert_eq!(glass.pane_text, None, "Glass boxes its open page");
            assert_eq!(glass, super::super::page::inks(mode));
        }
    }

    #[test]
    fn each_state_draws_its_own_face() {
        for mode in Mode::ALL {
            for (part, states) in PARTS {
                let drawn: Vec<u64> = states
                    .iter()
                    .map(|&s| fnv(&frame(mode, part, s, 1)))
                    .collect();
                for i in 0..drawn.len() {
                    assert!(
                        !drawn[i + 1..].contains(&drawn[i]),
                        "{mode:?} {part:?} {:?} is its own face",
                        states[i]
                    );
                }
            }
        }
    }

    /// Dark mode's focus alone is a cyan outline well lighter than a dark list's face.
    #[test]
    fn the_dark_focus_outline_is_light_cyan() {
        let lum = |p: u32| [16, 8, 0].map(|sh| (p >> sh) & 0xFF).iter().sum::<u32>();
        for d in [1, 2] {
            let c = frame(Mode::Dark, Part::ListItem, State::Focused, d);
            let outline = c.get(c.width as i32 / 2, 0);
            assert_eq!(outline >> 24, 0xFF, "the outline is opaque at {d}");
            assert!(
                lum(outline) > 3 * 0x35 + 240,
                "outline {outline:08X} is light at {d}"
            );
            assert!(
                outline & 0xFF > (outline >> 16 & 0xFF) + 80,
                "outline {outline:08X} is cyan at {d}"
            );
        }
    }

    #[test]
    fn boxes_have_clear_corners_and_soft_curves_at_scale_2() {
        for mode in Mode::ALL {
            for (part, states) in [PARTS[0], PARTS[1], PARTS[3]] {
                for &state in states {
                    let c = frame(mode, part, state, 2);
                    let (w, h) = (c.width as i32, c.height as i32);
                    for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
                        assert_eq!(
                            c.get(x, y) >> 24,
                            0,
                            "{mode:?} {part:?} {state:?}: corner ({x}, {y}) is clear"
                        );
                    }
                    let curved = (0..6).flat_map(|y| (0..6).map(move |x| (x, y)));
                    assert!(
                        curved
                            .map(|(x, y)| c.get(x, y) >> 24)
                            .any(|a| a > 0 && a < 0xFF),
                        "{mode:?} {part:?} {state:?}: the corner has partly covered pixels"
                    );
                }
            }
        }
    }

    #[test]
    fn the_nine_grids_double_their_insets_at_scale_2() {
        let st = |d| style(&settings(Style::Onyx, Mode::Light)).at_scale(d);
        let (one, two) = (st(1), st(2));
        for (part, states) in PARTS {
            let (a, b) = (one.part(part).unwrap(), two.part(part).unwrap());
            assert_eq!(a.sizing, b.sizing, "{part:?}: insets are design pixels");
            let (fa, fb) = (a.frame(states[0]), b.frame(states[0]));
            assert_eq!(
                (fb.width, fb.height),
                (2 * fa.width, 2 * fa.height),
                "{part:?}"
            );
        }
    }

    #[test]
    fn the_side_pane_runs_blue_to_green_under_white_tasks_in_either_mode() {
        for mode in Mode::ALL {
            let inks = style(&settings(Style::Onyx, mode)).page.unwrap();
            let (top, foot) = (inks.pane[0], inks.pane[3]);
            assert!(
                top.b > top.g && foot.g > foot.b,
                "{mode:?}: {top:?} to {foot:?}"
            );
            assert_eq!(inks.task, Color::rgb(0xFF, 0xFF, 0xFF));
            let text = inks.pane_text.expect("Onyx bullets its open page");
            assert_eq!(text.label, inks.task, "{mode:?}: labels read white");
            let content = super::super::page::inks(mode);
            assert_eq!(
                (inks.heading, inks.link, inks.link_hot),
                (content.heading, content.link, content.link_hot),
                "{mode:?}: the content keeps Glass's inks"
            );
        }
        let light = page_inks(Mode::Light).pane;
        let dark = page_inks(Mode::Dark).pane;
        assert!(dark.iter().zip(light).all(|(d, l)| d.g < l.g));
    }
}
