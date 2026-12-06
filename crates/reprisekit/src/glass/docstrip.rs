//! The document strip off the frame's glass ([`Part::DocStrip`], [`Part::DocTab`]) under a
//! command bar: a pale band closed by a line and a white row, soft tabs rounded at the top, a
//! hot tab in the style's hover blue, and the open tab white down through the line so it joins
//! the page under the strip. The tab is Glass's document tab shape ([`doctab::tab`]) in a
//! [`Palette`]'s inks: [`GLASS`] continues Glass's pale blue command bar, [`ONYX`] sits under
//! Onyx's dark band. Dark mode remaps the strip and the closed and open tabs as dark Glass remaps
//! its control art; the hot tab has dark inks of its own.

use super::{Mode, commandbar, dark, doctab};
use crate::raster::Insets;
use crate::shape::{Px, Stops, centre, draw, premul};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

/// The strip at 100% text: its tabs' row with the open tab's 2 px over it, then [`LIP`] rows,
/// the line the closed tabs stand on and the page's top row. The band over the lip stretches.
const STRIP_H: i32 = 22;
const STRIP_W: i32 = 1;
const LIP: i32 = 2;
const PAGE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

/// One state's line round the tab, the light line inside it and its body's top and foot.
#[derive(Clone, Copy)]
struct Inks {
    outline: Color,
    inner: Color,
    top: Color,
    foot: Color,
}

/// A style's strip: the band's top and foot, the lip's line, the close box's and new-tab part's
/// glyphs, and its tabs closed, hot, open, and hot in dark mode, where the remap would carry the
/// pale hot faces to the closed tab's lightness.
pub(super) struct Palette {
    band: [Color; 2],
    lip_line: Color,
    glyph: Color,
    closed: Inks,
    hot: Inks,
    open: Inks,
    dark_hot: Inks,
}

/// Glass: pale blues shading down from the command bar, the bar's foot line under the tabs, a
/// hot tab in the selection's blue.
pub(super) const GLASS: Palette = Palette {
    band: [Color::rgb(0xF3, 0xF7, 0xFC), Color::rgb(0xDC, 0xE6, 0xF2)],
    lip_line: commandbar::FOOT_LINE,
    glyph: Color::rgb(0x4D, 0x62, 0x80),
    closed: Inks {
        outline: Color::rgb(0xB2, 0xC1, 0xD3),
        inner: Color::rgb(0xF9, 0xFB, 0xFE),
        top: Color::rgb(0xF1, 0xF5, 0xFA),
        foot: Color::rgb(0xDF, 0xE7, 0xF2),
    },
    hot: Inks {
        outline: Color::rgb(0x8D, 0xB2, 0xE3),
        inner: Color::rgb(0xFC, 0xFD, 0xFE),
        top: Color::rgb(0xF1, 0xF6, 0xFE),
        foot: Color::rgb(0xDC, 0xEA, 0xFC),
    },
    open: Inks {
        outline: commandbar::FOOT_LINE,
        inner: PAGE,
        top: Color::rgb(0xFA, 0xFC, 0xFE),
        foot: PAGE,
    },
    dark_hot: Inks {
        outline: Color::rgb(0x5A, 0x86, 0xC0),
        inner: Color::rgb(0x52, 0x6C, 0x8C),
        top: Color::rgb(0x46, 0x5E, 0x7C),
        foot: Color::rgb(0x36, 0x4C, 0x68),
    },
};

const ONYX_LINE: Color = Color::rgb(0x9D, 0xB4, 0xC2);

/// Onyx: a pale blue-grey band, a hot tab in the item boxes' pale cyan (in dark mode a slate
/// blue between the closed and open tabs' lightness), glyphs a slate grey lighter than the labels.
pub(super) const ONYX: Palette = Palette {
    band: [Color::rgb(0xE9, 0xF0, 0xF4), Color::rgb(0xD5, 0xE2, 0xEA)],
    lip_line: ONYX_LINE,
    glyph: Color::rgb(0x4A, 0x5C, 0x6A),
    closed: Inks {
        outline: Color::rgb(0xAE, 0xC1, 0xCD),
        inner: Color::rgb(0xF8, 0xFB, 0xFC),
        top: Color::rgb(0xF2, 0xF6, 0xF8),
        foot: Color::rgb(0xDF, 0xE9, 0xEE),
    },
    hot: Inks {
        outline: Color::rgb(0x8C, 0xC6, 0xE3),
        inner: Color::rgb(0xFA, 0xFD, 0xFE),
        top: Color::rgb(0xE4, 0xF4, 0xFC),
        foot: Color::rgb(0xC4, 0xE5, 0xF7),
    },
    open: Inks {
        outline: ONYX_LINE,
        inner: PAGE,
        top: Color::rgb(0xF7, 0xFB, 0xFD),
        foot: PAGE,
    },
    dark_hot: Inks {
        outline: Color::rgb(0x4F, 0x8F, 0xB8),
        inner: Color::rgb(0x3A, 0x52, 0x62),
        top: Color::rgb(0x21, 0x34, 0x41),
        foot: Color::rgb(0x1E, 0x30, 0x3C),
    },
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
fn inks(p: &Palette, mode: Mode, state: State) -> Inks {
    let light = match state {
        State::Hot => p.hot,
        State::Checked => p.open,
        _ => p.closed,
    };
    match (mode, state) {
        (Mode::Light, _) => light,
        (Mode::Dark, State::Hot) => p.dark_hot,
        (Mode::Dark, _) => light.remapped(),
    }
}

fn solid(c: Color) -> Px {
    premul(c, 0xFF)
}

/// [`Part::DocStrip`] and [`Part::DocTab`] in `p`'s inks in `mode` at `d`.
pub(super) fn parts(p: &Palette, mode: Mode, d: i32) -> [(Part, PartImage); 2] {
    let strip = match mode {
        Mode::Light => strip(p, d),
        Mode::Dark => dark::remap_part(strip(p, d)),
    };
    let tabs = doctab::tab(d, |state| inks(p, mode, state).solid());
    [(Part::DocStrip, strip), (Part::DocTab, tabs)]
}

/// The close box's and the new-tab part's glyph ink in `mode`.
pub(super) fn glyph_ink(p: &Palette, mode: Mode) -> Color {
    match mode {
        Mode::Light => p.glyph,
        Mode::Dark => dark::remap_color(p.glyph),
    }
}

fn strip(p: &Palette, d: i32) -> PartImage {
    let band = p.band.map(solid);
    let stops = [(0.0, band[0]), (f64::from(STRIP_H - LIP - 1), band[1])];
    let atlas = draw(STRIP_W, STRIP_H, d, |_, y| match y as i32 / d {
        r if r == STRIP_H - LIP => solid(p.lip_line),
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

    const STYLES: [(Style, &Palette); 2] = [(Style::Glass, &GLASS), (Style::Onyx, &ONYX)];

    fn settings(look: Style, mode: Mode) -> Settings {
        Settings {
            style: look,
            mode,
            ..Settings::default()
        }
    }

    fn frame(look: Style, mode: Mode, part: Part, state: State, d: i32) -> Canvas {
        let st = style(&settings(look, mode)).at_scale(d);
        let img = st.part(part).expect("the part is built");
        img.atlas.copy_rect(img.frame(state))
    }

    #[test]
    fn doc_strip_and_tabs_pin_per_style_state_mode_and_scale() {
        for (look, pins) in [
            (Style::Glass, "glass/glass_doctabs"),
            (Style::Onyx, "glass/onyx_doctabs"),
        ] {
            let mut got = Vec::new();
            for mode in [Mode::Light, Mode::Dark] {
                for d in [1, 2] {
                    let strip = frame(look, mode, Part::DocStrip, State::Normal, d);
                    got.push((format!("{mode:?} strip {d}"), fnv(&strip)));
                    for state in doctab::STATES {
                        let tab = frame(look, mode, Part::DocTab, state, d);
                        got.push((format!("{mode:?} tab {state:?} {d}"), fnv(&tab)));
                    }
                }
            }
            crate::pins::check(pins, &got);
        }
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
        for (look, _) in STYLES {
            for mode in Mode::ALL {
                for d in [1, 2] {
                    let [n, h, o] = doctab::STATES.map(|s| frame(look, mode, Part::DocTab, s, d));
                    assert!(n != h && h != o && n != o, "{look:?} {mode:?} at {d}");
                    for (c, state) in [(&n, "closed"), (&h, "hot"), (&o, "open")] {
                        let right = doctab::W * d - 1;
                        let at = format!("{look:?} {mode:?} {state} at {d}");
                        assert_eq!(c.get(0, 0) >> 24, 0, "{at}: top-left clear");
                        assert_eq!(c.get(right, 0) >> 24, 0, "{at}: top-right clear");
                        assert_eq!(c.get(0, 10 * d) >> 24, 0xFF, "{at}: left line");
                        assert_eq!(c.get(5 * d, 10 * d) >> 24, 0xFF, "{at}: solid");
                    }
                    let strip = frame(look, mode, Part::DocStrip, State::Normal, d);
                    let (line, page) = (
                        strip.get(0, (STRIP_H - 2) * d),
                        strip.get(0, (STRIP_H - 1) * d),
                    );
                    let foot = doctab::H * d - 1;
                    let at = format!("{look:?} {mode:?} at {d}");
                    assert_eq!(
                        o.get(5 * d, foot),
                        page,
                        "{at}: the open tab ends in the page"
                    );
                    assert_eq!(
                        o.get(0, foot),
                        line,
                        "{at}: and its sides in the lip's line"
                    );
                }
            }
        }
    }

    fn luma(argb: u32) -> i32 {
        let ch = |sh: u32| ((argb >> sh) & 0xFF) as i32;
        (299 * ch(16) + 587 * ch(8) + 114 * ch(0)) / 1000
    }

    /// A style's hover strength at the tab's body: how much lighter than a closed tab a hot one
    /// is in dark mode, whether it stays darker than the open tab there, and how far a channel of
    /// its body moves in light mode. Onyx's dark closed and open tabs sit 12 luma apart.
    struct Hover {
        dark_lift: i32,
        under_open: bool,
        light_body: i32,
    }

    fn hover(look: Style) -> Hover {
        match look {
            Style::Onyx => Hover {
                dark_lift: 5,
                under_open: true,
                light_body: 14,
            },
            _ => Hover {
                dark_lift: 24,
                under_open: false,
                light_body: 0,
            },
        }
    }

    /// How far a channel of a hot tab's outline moves in light mode, where the tab turns blue at
    /// about the same lightness.
    const LIGHT_HOT_SHIFT: i32 = 24;

    fn shift(a: u32, b: u32) -> i32 {
        [16, 8, 0]
            .map(|sh| (((a >> sh) & 0xFF) as i32 - ((b >> sh) & 0xFF) as i32).abs())
            .into_iter()
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn a_hot_tab_reads_clearly_against_a_closed_one_in_either_mode() {
        for (look, _) in STYLES {
            let want = hover(look);
            for d in [1, 2] {
                let at = |mode, state, x| frame(look, mode, Part::DocTab, state, d).get(x, 10 * d);
                let body = |mode, state| at(mode, state, 5 * d);
                let [n, h, o] = doctab::STATES.map(|s| body(Mode::Dark, s));
                assert!(
                    luma(h) - luma(n) >= want.dark_lift,
                    "{look:?} dark at {d}: hot {h:08X} over closed {n:08X}"
                );
                assert!(
                    !want.under_open || luma(h) < luma(o),
                    "{look:?} dark at {d}: hot {h:08X} under open {o:08X}"
                );
                let (n, h) = (
                    at(Mode::Light, State::Normal, 0),
                    at(Mode::Light, State::Hot, 0),
                );
                assert!(
                    shift(h, n) >= LIGHT_HOT_SHIFT,
                    "{look:?} light at {d}: hot outline {h:08X} against closed {n:08X}"
                );
                let (n, h) = (
                    body(Mode::Light, State::Normal),
                    body(Mode::Light, State::Hot),
                );
                assert!(
                    shift(h, n) >= want.light_body,
                    "{look:?} light at {d}: hot body {h:08X} against closed {n:08X}"
                );
            }
        }
    }

    #[test]
    fn a_tabs_curved_top_is_smooth_at_scale_2() {
        for (look, _) in STYLES {
            for state in doctab::STATES {
                let c = frame(look, Mode::Light, Part::DocTab, state, 2);
                let soft = (0..8).any(|y| (1..0xFF).contains(&(c.get(0, y) >> 24)));
                assert!(
                    soft,
                    "{look:?} {state:?}: the corner's curve is anti-aliased"
                );
            }
        }
    }

    #[test]
    fn the_strip_ends_in_its_line_and_the_page() {
        for (look, p) in STYLES {
            for d in [1, 2] {
                let c = frame(look, Mode::Light, Part::DocStrip, State::Normal, d);
                let row = |r: i32| c.get(0, r * d + d - 1);
                let at = format!("{look:?} at {d}");
                assert_eq!(row(STRIP_H - 2), p.lip_line.argb(), "{at}");
                assert_eq!(row(STRIP_H - 1), PAGE.argb(), "{at}");
                assert_ne!(row(0), row(STRIP_H - 3), "{at}: the band shades down");
            }
        }
    }

    #[test]
    fn the_parts_double_at_scale_2_with_the_same_grid() {
        for (look, p) in STYLES {
            let one = style(&settings(look, Mode::Light));
            let two = one.at_scale(2);
            for part in [Part::DocStrip, Part::DocTab] {
                let (a, b) = (one.part(part).unwrap(), two.part(part).unwrap());
                assert_eq!(b.scale, 2, "{look:?} {part:?}");
                assert_eq!(
                    (b.atlas.width, b.atlas.height),
                    (2 * a.atlas.width, 2 * a.atlas.height),
                    "{look:?} {part:?}"
                );
                assert_eq!(a.sizing, b.sizing, "{look:?} {part:?}: design insets");
            }
            let mut c = Canvas::new(60, 30);
            one.draw(
                &mut c,
                Rect::new(0, 0, 60, 30),
                Part::DocStrip,
                State::Normal,
                1,
            );
            let at = format!("{look:?}: a taller strip keeps its lip at its foot");
            assert_eq!(c.get(30, 28), p.lip_line.argb(), "{at}");
            assert_eq!(c.get(30, 29), PAGE.argb(), "{at}");
        }
    }
}
