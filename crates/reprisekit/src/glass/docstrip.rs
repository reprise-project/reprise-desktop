//! The document strip off the frame's glass ([`Part::DocStrip`], [`Part::DocTab`]), under a command
//! bar: Glass's document tab shape ([`doctab::tab`]) in a [`Palette`]'s inks. Dark mode remaps the
//! strip and the closed and open tabs as dark Glass remaps its control art; the hot tab has dark
//! inks of its own.

use super::{Mode, commandbar, dark, doctab};
use crate::raster::Insets;
use crate::shape::{Px, Stops, centre, draw, premul};
use crate::style::{Layout, Part, PartImage, State};
use crate::theme::Color;

/// At 100% text: the tabs' row with the open tab's 2 px over it, [`LIP`] rows, the closed tabs'
/// line and the page's top row. The band over the lip stretches.
const STRIP_H: i32 = 22;
const STRIP_W: i32 = 1;
const LIP: i32 = 2;
const PAGE: Color = Color::rgb(0xFF, 0xFF, 0xFF);

/// The line round the tab, the light line inside it and its body's top and foot.
#[derive(Clone, Copy)]
struct Inks {
    outline: Color,
    inner: Color,
    top: Color,
    foot: Color,
}

/// `dark_hot` is there because the remap would carry the pale hot faces to the closed tab's
/// lightness.
pub(super) struct Palette {
    band: [Color; 2],
    lip_line: Color,
    glyph: Color,
    closed: Inks,
    hot: Inks,
    open: Inks,
    dark_hot: Inks,
}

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
        inner: Color::rgb(0xFA, 0xFC, 0xFE),
        top: Color::rgb(0xE6, 0xEF, 0xFD),
        foot: Color::rgb(0xCA, 0xDD, 0xF8),
    },
    open: Inks {
        outline: commandbar::FOOT_LINE,
        inner: PAGE,
        top: Color::rgb(0xFA, 0xFC, 0xFE),
        foot: PAGE,
    },
    dark_hot: Inks {
        outline: Color::rgb(0x5A, 0x86, 0xC0),
        inner: Color::rgb(0x3A, 0x52, 0x70),
        top: Color::rgb(0x22, 0x35, 0x4C),
        foot: Color::rgb(0x1E, 0x30, 0x46),
    },
};

const ONYX_LINE: Color = Color::rgb(0x9D, 0xB4, 0xC2);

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
    open: Inks { outline: ONYX_LINE, inner: PAGE, top: Color::rgb(0xF7, 0xFB, 0xFD), foot: PAGE },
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

/// Dark mode remaps the closed and open tabs as it remaps the strip, so the open tab still joins
/// the page.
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

pub(super) fn parts(p: &Palette, mode: Mode, d: i32) -> [(Part, PartImage); 2] {
    let strip = match mode {
        Mode::Light => strip(p, d),
        Mode::Dark => dark::remap_part(strip(p, d)),
    };
    let tabs = doctab::tab(d, |state| inks(p, mode, state).solid());
    [(Part::DocStrip, strip), (Part::DocTab, tabs)]
}

/// For the close box and the new-tab part.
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
        Settings { style: look, mode, ..Settings::default() }
    }

    fn frame(look: Style, mode: Mode, part: Part, state: State, d: i32) -> Canvas {
        let st = style(&settings(look, mode)).at_scale(d);
        let img = st.part(part).expect("the part is built");
        img.atlas.copy_rect(img.frame(state))
    }

    #[test]
    fn doc_strip_and_tabs_pin_per_style_state_mode_and_scale() {
        for (look, pins) in
            [(Style::Glass, "glass/glass_doctabs"), (Style::Onyx, "glass/onyx_doctabs")]
        {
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

    fn luma(argb: u32) -> i32 {
        let ch = |sh: u32| ((argb >> sh) & 0xFF) as i32;
        (299 * ch(16) + 587 * ch(8) + 114 * ch(0)) / 1000
    }

    /// A hot tab's body in dark mode: at least this much lighter than a closed tab, and darker
    /// than the open one, which sits 12 luma over the closed tab in both styles.
    const DARK_HOT_LIFT: i32 = 5;
    /// How far a channel of a hot tab's body moves from a closed one's in light mode.
    const LIGHT_HOT_BODY: i32 = 14;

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
            for d in [1, 2] {
                let at = |mode, state, x| frame(look, mode, Part::DocTab, state, d).get(x, 10 * d);
                let body = |mode, state| at(mode, state, 5 * d);
                let [n, h, o] = doctab::STATES.map(|s| body(Mode::Dark, s));
                assert!(
                    luma(h) - luma(n) >= DARK_HOT_LIFT,
                    "{look:?} dark at {d}: hot {h:08X} over closed {n:08X}"
                );
                assert!(luma(h) < luma(o), "{look:?} dark at {d}: hot {h:08X} under open {o:08X}");
                let (n, h) = (at(Mode::Light, State::Normal, 0), at(Mode::Light, State::Hot, 0));
                assert!(
                    shift(h, n) >= LIGHT_HOT_SHIFT,
                    "{look:?} light at {d}: hot outline {h:08X} against closed {n:08X}"
                );
                let (n, h) = (body(Mode::Light, State::Normal), body(Mode::Light, State::Hot));
                assert!(
                    shift(h, n) >= LIGHT_HOT_BODY,
                    "{look:?} light at {d}: hot body {h:08X} against closed {n:08X}"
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
    fn a_taller_strip_keeps_its_lip_at_its_foot() {
        for (look, p) in STYLES {
            let one = style(&settings(look, Mode::Light));
            let mut c = Canvas::new(60, 30);
            one.draw(&mut c, Rect::new(0, 0, 60, 30), Part::DocStrip, State::Normal, 1);
            let at = format!("{look:?}");
            assert_eq!(c.get(30, 28), p.lip_line.argb(), "{at}");
            assert_eq!(c.get(30, 29), PAGE.argb(), "{at}");
        }
    }
}
