//! Device icons for reprise-bluetooth, from the PNGs in [`icons`].

use crate::art::icons;
use crate::raster::Canvas;
use crate::theme::Color;

pub const SIZE: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Device {
    Headphones,
    Headset,
    Speaker,
    Gamepad,
    Keyboard,
    Mouse,
    Phone,
    Computer,
    Generic,
}

pub const ALL: [Device; 9] = [
    Device::Headphones,
    Device::Headset,
    Device::Speaker,
    Device::Gamepad,
    Device::Keyboard,
    Device::Mouse,
    Device::Phone,
    Device::Computer,
    Device::Generic,
];

fn icon(d: Device) -> &'static icons::Icon {
    match d {
        Device::Headphones => &icons::HEADPHONES,
        Device::Headset => &icons::HEADSET,
        Device::Speaker => &icons::SPEAKER,
        Device::Gamepad => &icons::GAMEPAD,
        Device::Keyboard => &icons::KEYBOARD,
        Device::Mouse => &icons::MOUSE,
        Device::Phone => &icons::PHONE,
        Device::Computer | Device::Generic => &icons::COMPUTER,
    }
}

const GLASS: Color = Color::rgb(0, 88, 208);
const SHADOW: Color = Color::rgb(0, 0, 128);
const LIGHT: Color = Color::rgb(0, 128, 0);

/// The computer's colours turned to greys of about their lightness, so a
/// greyed icon keeps its outline, bezel, glass and base apart.
fn grey(c: Color) -> Option<Color> {
    Some(match c {
        GLASS | LIGHT => Color::rgb(80, 80, 80),
        SHADOW => Color::rgb(40, 40, 40),
        c => c,
    })
}

pub fn draw(d: Device) -> Canvas {
    let mut c = Canvas::new(SIZE, SIZE);
    if d == Device::Generic {
        icon(d).paint_inked(&mut c, 0, 0, 1, grey);
        icons::BLUETOOTH.paint(&mut c, 15, 15, 1);
    } else {
        icon(d).paint(&mut c, 0, 0, 1);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(ch: char) -> Option<Color> {
        Some(match ch {
            'k' => Color::rgb(0, 0, 0),
            'd' => Color::rgb(64, 64, 64),
            'l' => Color::rgb(192, 192, 192),
            'w' => Color::rgb(255, 255, 255),
            'b' => GLASS,
            'n' => SHADOW,
            'r' => Color::rgb(200, 0, 0),
            's' => LIGHT,
            _ => return None,
        })
    }

    fn inked(c: &Canvas) -> usize {
        (0..SIZE as i32)
            .flat_map(|y| (0..SIZE as i32).map(move |x| (x, y)))
            .filter(|&(x, y)| c.get(x, y) >> 24 != 0)
            .count()
    }

    #[test]
    fn every_device_draws_inside_a_clear_one_pixel_margin() {
        for d in ALL {
            let c = draw(d);
            assert_eq!((c.width, c.height), (SIZE, SIZE), "{d:?}");
            assert!(inked(&c) > 120, "{d:?} has a body");
            for i in 0..SIZE as i32 {
                for (x, y) in [(i, 0), (i, 31), (0, i), (31, i)] {
                    assert_eq!(c.get(x, y) >> 24, 0, "{d:?} leaves ({x}, {y}) clear");
                }
            }
        }
    }

    #[test]
    fn no_two_devices_share_a_picture() {
        for (i, a) in ALL.iter().enumerate() {
            for b in &ALL[i + 1..] {
                assert_ne!(draw(*a).pixels, draw(*b).pixels, "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn a_generic_device_is_greyed_but_for_its_blue_badge() {
        let generic = draw(Device::Generic);
        let greyed = |ch| ink(ch).and_then(grey).unwrap().argb();
        assert_eq!(generic.get(15, 10), greyed('b'));
        assert_eq!(generic.get(23, 10), greyed('n'));
        assert_eq!(generic.get(6, 10), greyed('w'));
        assert_eq!(generic.get(19, 22), ink('b').unwrap().argb());
    }

    #[test]
    #[ignore = "preview for scripts/pixels-unchanged.sh"]
    fn render_devicons() {
        let mut c = Canvas::new(9 * 40, 80);
        c.fill_rect(c.bounds(), Color::rgb(212, 208, 200));
        for (i, d) in ALL.iter().enumerate() {
            c.blit_over(4 + 40 * i as i32, 4, &draw(*d));
            c.blit_over(4 + 40 * i as i32, 42, &draw(*d).resample_box(16, 16));
        }
        crate::raster::write_preview(&c, "devicons.png");
    }
}
