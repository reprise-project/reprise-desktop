//! The security page in Classic, Blue, Glass, Onyx and Glass in High Contrast Black at 800x600, at
//! rest and with Cancel lit, the power button focused, Switch User and Change a password greyed
//! and the access keys underlined, written to
//! `target/reprisekit-gallery-security@<scale>.png`.

use crate::interfaces::{default_wallpaper, theme_with};
use reprisekit::glass::contrast::Contrast;
use reprisekit::glass::{Settings, Style};
use reprisekit::interface::Interface;
use reprisekit::interfaces::security::{draw_security, security_layout};
use reprisekit::raster::{Canvas, Rect};
use reprisekit::security::{Item, Part, Security};
use reprisekit::text::TextRenderer;
use reprisekit::theme::Color;
use reprisekit::wallpapers;

const OUTPUT: Rect = Rect::new(0, 0, 800, 600);
const GAP: i32 = 10;

pub fn render(scale: i32) -> Canvas {
    let onyx = Settings {
        style: Style::Onyx,
        ..Default::default()
    };
    let contrast = Settings {
        contrast: Some(Contrast::Black),
        ..Default::default()
    };
    let looks = [
        (Interface::Classic, Settings::default()),
        (Interface::Blue, Settings::default()),
        (Interface::Glass, Settings::default()),
        (Interface::Glass, onyx),
        (Interface::Glass, contrast),
    ];
    let at = |i: i32, n: i32| (GAP + i * (n + GAP)) * scale;
    let mut c = Canvas::new(at(5, OUTPUT.width) as u32, at(2, OUTPUT.height) as u32);
    c.fill_rect(c.bounds(), Color::rgb(0x60, 0x60, 0x60));
    for (col, (i, g)) in looks.iter().enumerate() {
        let theme = theme_with(*i, Default::default(), false, g).scaled(scale);
        let text = TextRenderer::load(&theme.fonts);
        let rest = Security::new(*i, Vec::new());
        let mut lit = Security::new(*i, vec![Item::Password]);
        lit.disconnect = true;
        lit.hover(Some(Part::Cancel));
        lit.focus = Part::Power;
        lit.underlined = true;
        for (row, m) in [rest, lit].iter().enumerate() {
            let l = security_layout(m, &theme, &text, OUTPUT);
            let (w, h) = (
                (OUTPUT.width * scale) as u32,
                (OUTPUT.height * scale) as u32,
            );
            let mut screen = match default_wallpaper(*i) {
                Some(b) if *i == Interface::Glass => wallpapers::render(b, w, h, 0),
                _ => Canvas::new(w, h),
            };
            draw_security(&mut screen, m, &l, &theme, text.for_output(scale), scale);
            c.blit_canvas(
                at(col as i32, OUTPUT.width),
                at(row as i32, OUTPUT.height),
                &screen,
            );
        }
    }
    c
}
