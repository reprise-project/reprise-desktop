//! Onyx's document strip off the frame's glass ([`Part::DocStrip`], [`Part::DocTab`]): a pale
//! blue-grey band under the command bar closed by a line and a white row, soft tabs rounded at
//! the top, a hot tab in the item boxes' pale cyan, and the open tab white down through the line
//! so it joins the page under the strip. The tab is Glass's document tab shape ([`doctab::tab`])
//! in Onyx's inks. Dark mode remaps the strip and the closed and open tabs as dark Glass remaps
//! its control art; the hot tab has dark inks of its own.

use super::doctab;
use super::{Mode, dark};
use crate::raster::Insets;
use crate::shape::{Px, Stops, centre, draw, premul};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

/// The strip at 100% text: its tabs' row with the open tab's 2 px over it, then [`LIP`] rows,
/// the line the closed tabs stand on and the page's top row. The band over the lip stretches.
const STRIP_H: i32 = 22;
const STRIP_W: i32 = 1;
const LIP: i32 = 2;
const BAND: [Color; 2] = [Color::rgb(0xE9, 0xF0, 0xF4), Color::rgb(0xD5, 0xE2, 0xEA)];
const LIP_LINE: Color = Color::rgb(0x9D, 0xB4, 0xC2);
const PAGE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

/// The close box's and the new-tab part's glyphs: a slate grey lighter than the labels.
const GLYPH_INK: Color = Color::rgb(0x4A, 0x5C, 0x6A);

/// One state's line round the tab, the light line inside it and its body's top and foot.
#[derive(Clone, Copy)]
struct Inks {
    outline: Color,
    inner: Color,
    top: Color,
    foot: Color,
}

const CLOSED: Inks = Inks {
    outline: Color::rgb(0xAE, 0xC1, 0xCD),
    inner: Color::rgb(0xF8, 0xFB, 0xFC),
    top: Color::rgb(0xF2, 0xF6, 0xF8),
    foot: Color::rgb(0xDF, 0xE9, 0xEE),
};

const HOT: Inks = Inks {
    outline: Color::rgb(0x8C, 0xC6, 0xE3),
    inner: Color::rgb(0xFA, 0xFD, 0xFE),
    top: Color::rgb(0xEE, 0xF8, 0xFC),
    foot: Color::rgb(0xD2, 0xEB, 0xF8),
};

/// The open tab's outline is the lip's line, so the line runs up its sides and over its top.
const OPEN: Inks = Inks {
    outline: LIP_LINE,
    inner: PAGE,
    top: Color::rgb(0xF7, 0xFB, 0xFD),
    foot: PAGE,
};

/// Dark mode's hot tab: the remap would carry [`HOT`]'s pale faces to the closed tab's
/// lightness, so it has its own steel blue, lighter than a closed tab.
const DARK_HOT: Inks = Inks {
    outline: Color::rgb(0x4F, 0x8F, 0xB8),
    inner: Color::rgb(0x4A, 0x6A, 0x80),
    top: Color::rgb(0x3E, 0x5A, 0x6E),
    foot: Color::rgb(0x2F, 0x4B, 0x60),
};

impl Inks {
    fn remapped(self) -> Inks {
        Inks {
            outline: dark::remap_color(self.outline),
            inner: dark::remap_color(self.inner),
            top: dark::remap_color(self.top),
            foot: dark::remap_color(self.foot),
        }
    }

    fn solid(self) -> doctab::Inks {
        doctab::Inks {
            rim: solid(self.outline),
            inner: solid(self.inner),
            top: solid(self.top),
            bottom: solid(self.foot),
        }
    }
}

/// A tab's inks in `mode`: dark mode remaps the closed and open tabs as it remaps the strip,
/// so the open tab still joins the page.
fn inks(mode: Mode, state: State) -> Inks {
    let light = match state {
        State::Hot => HOT,
        State::Checked => OPEN,
        _ => CLOSED,
    };
    match (mode, state) {
        (Mode::Light, _) => light,
        (Mode::Dark, State::Hot) => DARK_HOT,
        (Mode::Dark, _) => light.remapped(),
    }
}

fn solid(c: Color) -> Px {
    premul(c, 0xFF)
}

/// [`Part::DocStrip`] and [`Part::DocTab`] in `mode` at `d`.
pub(super) fn parts(mode: Mode, d: i32) -> [(Part, PartImage); 2] {
    let strip = match mode {
        Mode::Light => strip(d),
        Mode::Dark => dark::remap_part(strip(d)),
    };
    let tabs = doctab::tab(d, |state| inks(mode, state).solid());
    [(Part::DocStrip, strip), (Part::DocTab, tabs)]
}

/// The close box's and the new-tab part's glyph ink in `mode`.
pub(super) fn glyph_ink(mode: Mode) -> Color {
    match mode {
        Mode::Light => GLYPH_INK,
        Mode::Dark => dark::remap_color(GLYPH_INK),
    }
}

fn strip(d: i32) -> PartImage {
    let band = BAND.map(solid);
    let stops = [(0.0, band[0]), (f64::from(STRIP_H - LIP - 1), band[1])];
    let atlas = draw(STRIP_W, STRIP_H, d, |_, y| match y as i32 / d {
        r if r == STRIP_H - LIP => solid(LIP_LINE),
        r if r > STRIP_H - LIP => solid(PAGE),
        _ => Stops(&stops).at(centre(y as i32, d)),
    });
    PartImage::new(atlas, &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(0, 0, 0, LIP))
        .at_scale(d)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::{Mode, Settings, Style, style};
    use crate::pins::fnv;
    use crate::raster::{Canvas, Rect};

    fn onyx(mode: Mode) -> Settings {
        Settings {
            style: Style::Onyx,
            mode,
            ..Settings::default()
        }
    }

    fn frame(mode: Mode, part: Part, state: State, d: i32) -> Canvas {
        let st = style(&onyx(mode)).at_scale(d);
        let img = st.part(part).expect("the part is built");
        img.atlas.copy_rect(img.frame(state))
    }

    #[test]
    fn onyx_doc_strip_and_tabs_pin_per_state_mode_and_scale() {
        let mut got = Vec::new();
        for mode in [Mode::Light, Mode::Dark] {
            for d in [1, 2] {
                let strip = frame(mode, Part::DocStrip, State::Normal, d);
                got.push((format!("{mode:?} strip {d}"), fnv(&strip)));
                for state in doctab::STATES {
                    let tab = frame(mode, Part::DocTab, state, d);
                    got.push((format!("{mode:?} tab {state:?} {d}"), fnv(&tab)));
                }
            }
        }
        crate::pins::check("glass/onyx_doctabs", &got);
    }

    #[test]
    fn the_strip_and_tabs_match_the_document_strips_rows() {
        use crate::controls::tabstrip;
        assert_eq!(LIP, tabstrip::DOC_LIP);
        assert_eq!(doctab::H, tabstrip::TAB_H);
        assert_eq!(STRIP_H, tabstrip::TAB_H + 2 + tabstrip::DOC_LIP);
    }

    #[test]
    fn a_tabs_top_corners_are_clear_its_sides_solid_and_its_states_differ() {
        for mode in Mode::ALL {
            for d in [1, 2] {
                let [n, h, o] = doctab::STATES.map(|s| frame(mode, Part::DocTab, s, d));
                assert!(n != h && h != o && n != o, "{mode:?} at {d}");
                for (c, state) in [(&n, "closed"), (&h, "hot"), (&o, "open")] {
                    let right = doctab::W * d - 1;
                    let at = format!("{mode:?} {state} at {d}");
                    assert_eq!(c.get(0, 0) >> 24, 0, "{at}: top-left clear");
                    assert_eq!(c.get(right, 0) >> 24, 0, "{at}: top-right clear");
                    assert_eq!(c.get(0, 10 * d) >> 24, 0xFF, "{at}: left line");
                    assert_eq!(c.get(5 * d, 10 * d) >> 24, 0xFF, "{at}: solid");
                }
                let strip = frame(mode, Part::DocStrip, State::Normal, d);
                let (line, page) = (
                    strip.get(0, (STRIP_H - 2) * d),
                    strip.get(0, (STRIP_H - 1) * d),
                );
                let foot = doctab::H * d - 1;
                assert_eq!(
                    o.get(5 * d, foot),
                    page,
                    "{mode:?}: the open tab ends in the page"
                );
                assert_eq!(
                    o.get(0, foot),
                    line,
                    "{mode:?}: and its sides in the lip's line"
                );
            }
        }
    }

    fn luma(argb: u32) -> i32 {
        let ch = |sh: u32| ((argb >> sh) & 0xFF) as i32;
        (299 * ch(16) + 587 * ch(8) + 114 * ch(0)) / 1000
    }

    /// How much lighter a hot tab's body is than a closed one's in dark mode, and how far a
    /// channel of its outline moves in light mode, where the tab turns cyan at the same lightness.
    const DARK_HOT_LIFT: i32 = 24;
    const LIGHT_HOT_SHIFT: i32 = 24;

    #[test]
    fn a_hot_tab_reads_clearly_against_a_closed_one_in_either_mode() {
        for d in [1, 2] {
            let at = |mode, state, x| frame(mode, Part::DocTab, state, d).get(x, 10 * d);
            let body = |mode, state| at(mode, state, 5 * d);
            let (n, h) = (
                body(Mode::Dark, State::Normal),
                body(Mode::Dark, State::Hot),
            );
            assert!(
                luma(h) - luma(n) >= DARK_HOT_LIFT,
                "dark at {d}: hot {h:08X} over closed {n:08X}"
            );
            let (n, h) = (
                at(Mode::Light, State::Normal, 0),
                at(Mode::Light, State::Hot, 0),
            );
            let shift = [16, 8, 0]
                .map(|sh| (((h >> sh) & 0xFF) as i32 - ((n >> sh) & 0xFF) as i32).abs())
                .into_iter()
                .max()
                .unwrap_or(0);
            assert!(
                shift >= LIGHT_HOT_SHIFT,
                "light at {d}: hot {h:08X} against closed {n:08X}"
            );
        }
    }

    #[test]
    fn a_tabs_curved_top_is_smooth_at_scale_2() {
        for state in doctab::STATES {
            let c = frame(Mode::Light, Part::DocTab, state, 2);
            let soft = (0..8).any(|y| (1..0xFF).contains(&(c.get(0, y) >> 24)));
            assert!(soft, "{state:?}: the corner's curve is anti-aliased");
        }
    }

    #[test]
    fn the_strip_ends_in_its_line_and_the_page() {
        for d in [1, 2] {
            let c = frame(Mode::Light, Part::DocStrip, State::Normal, d);
            let row = |r: i32| c.get(0, r * d + d - 1);
            assert_eq!(row(STRIP_H - 2), LIP_LINE.argb(), "at {d}");
            assert_eq!(row(STRIP_H - 1), PAGE.argb(), "at {d}");
            assert_ne!(row(0), row(STRIP_H - 3), "the band shades down at {d}");
        }
    }

    #[test]
    fn the_parts_double_at_scale_2_with_the_same_grid() {
        let one = style(&onyx(Mode::Light));
        let two = one.at_scale(2);
        for part in [Part::DocStrip, Part::DocTab] {
            let (a, b) = (one.part(part).unwrap(), two.part(part).unwrap());
            assert_eq!(b.scale, 2, "{part:?}");
            assert_eq!(
                (b.atlas.width, b.atlas.height),
                (2 * a.atlas.width, 2 * a.atlas.height),
                "{part:?}"
            );
            assert_eq!(a.sizing, b.sizing, "{part:?}: design insets");
        }
        let mut c = Canvas::new(60, 30);
        one.draw(
            &mut c,
            Rect::new(0, 0, 60, 30),
            Part::DocStrip,
            State::Normal,
            1,
        );
        assert_eq!(
            c.get(30, 28),
            LIP_LINE.argb(),
            "a taller strip keeps its lip at its foot"
        );
        assert_eq!(c.get(30, 29), PAGE.argb());
    }

    #[test]
    fn glass_keeps_the_sheet_strip() {
        let glass = style(&Settings::default());
        assert!(glass.part(Part::DocStrip).is_none() && glass.part(Part::DocTab).is_none());
    }
}
