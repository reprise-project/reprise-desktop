//! The pale blue work area round a program's document (a picture editor's canvas surround),
//! lighter at its top. Dark Glass remaps both inks.

use crate::glass::Mode;
use crate::glass::dark::remap_color;
use crate::theme::Color;

const TOP: Color = Color::rgb(0xDB, 0xE5, 0xF1);
const FOOT: Color = Color::rgb(0xC4, 0xD2, 0xE4);

pub fn inks(mode: Mode) -> [Color; 2] {
    match mode {
        Mode::Light => [TOP, FOOT],
        Mode::Dark => [remap_color(TOP), remap_color(FOOT)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::Settings;
    use crate::interface::Interface;
    use crate::interfaces::{theme_for, theme_with};
    use crate::look::widgets::draw_workspace;
    use crate::pins::fnv;
    use crate::raster::{Canvas, Rect};
    use crate::theme::Theme;

    fn glass(mode: Mode) -> Theme {
        let g = Settings {
            mode,
            ..Settings::default()
        };
        theme_with(Interface::Glass, Default::default(), false, &g)
    }

    fn area(theme: &Theme, d: i32) -> Canvas {
        let mut c = Canvas::new((60 * d) as u32, (40 * d) as u32);
        draw_workspace(&mut c, &theme.paint(), Rect::new(0, 0, 60 * d, 40 * d));
        c
    }

    #[test]
    fn the_area_lightens_toward_its_top() {
        for mode in [Mode::Light, Mode::Dark] {
            let c = area(&glass(mode), 1);
            let [top, foot] = inks(mode);
            let luma = |v: u32| (v >> 16 & 0xFF) + (v >> 8 & 0xFF) + (v & 0xFF);
            assert!(luma(c.get(30, 0)) > luma(c.get(30, 39)), "{mode:?}");
            assert!(luma(c.get(30, 0)) <= luma(top.argb()), "{mode:?}: top");
            assert!(luma(c.get(30, 39)) >= luma(foot.argb()), "{mode:?}: foot");
            assert_eq!(c.get(0, 20), c.get(59, 20), "{mode:?}: each row is one ink");
        }
        let blue = |v: u32| (v & 0xFF) > (v >> 16 & 0xFF);
        assert!(
            blue(area(&glass(Mode::Light), 1).get(30, 20)),
            "a blue tint"
        );
    }

    #[test]
    fn classic_and_blue_fill_the_area_with_the_button_shadow() {
        for i in [Interface::Classic, Interface::Blue] {
            let theme = theme_for(i);
            let c = area(&theme, 1);
            assert_eq!(c.get(30, 0), theme.colors.button_shadow.argb(), "{i:?}");
            assert_eq!(c.get(30, 39), theme.colors.button_shadow.argb(), "{i:?}");
        }
    }

    #[test]
    fn the_area_pins_at_scale_1_and_2() {
        let mut got = Vec::new();
        for mode in [Mode::Light, Mode::Dark] {
            for d in [1, 2] {
                got.push((format!("{mode:?} {d}"), fnv(&area(&glass(mode), d))));
            }
        }
        crate::pins::check("glass/workspace", &got);
    }
}
