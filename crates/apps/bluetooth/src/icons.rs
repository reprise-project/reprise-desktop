//! The 32 px device icons the lists and sheets show, drawn once per kind.

use std::borrow::Cow;
use std::collections::HashMap;

use reprisekit::art::icons::{self, Icon};
use reprisekit::raster::Canvas;
use reprisekit::theme::{Color, TextUnits};

use crate::bz::Kind;

const SIZE: u32 = 32;

const DRAWN: [(Kind, &Icon); 9] = [
    (Kind::Headphones, &icons::HEADPHONES),
    (Kind::Headset, &icons::HEADSET),
    (Kind::Speaker, &icons::SPEAKER),
    (Kind::Gamepad, &icons::GAMEPAD),
    (Kind::Keyboard, &icons::KEYBOARD),
    (Kind::Mouse, &icons::MOUSE),
    (Kind::Phone, &icons::PHONE),
    (Kind::Computer, &icons::COMPUTER),
    (Kind::Other, &icons::COMPUTER),
];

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

fn draw((kind, icon): (Kind, &'static Icon)) -> (Kind, Canvas) {
    let mut c = Canvas::new(SIZE, SIZE);
    if kind == Kind::Other {
        icon.paint_inked(&mut c, 0, 0, 1, grey);
        icons::BLUETOOTH.paint(&mut c, 15, 15, 1);
    } else {
        icon.paint(&mut c, 0, 0, 1);
    }
    (kind, c)
}

pub struct Icons(HashMap<Kind, Canvas>);

impl Icons {
    pub fn new() -> Icons {
        Icons(DRAWN.map(draw).into())
    }

    pub fn get(&self, kind: Kind) -> &Canvas {
        &self.0[&kind]
    }

    pub fn tile(&self, kind: Kind, u: TextUnits) -> Cow<'_, Canvas> {
        let icon = self.get(kind);
        let side = u.len(SIZE as i32) as u32;
        match side == icon.width {
            true => Cow::Borrowed(icon),
            false => Cow::Owned(icon.resample_box(side, side)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unknown_device_is_greyed_but_for_its_blue_badge() {
        let icons = Icons::new();
        let c = icons.get(Kind::Other);
        assert_eq!(c.get(15, 10), Color::rgb(80, 80, 80).argb());
        assert_eq!(c.get(23, 10), Color::rgb(40, 40, 40).argb());
        assert_eq!(c.get(6, 10), Color::rgb(255, 255, 255).argb());
        assert_eq!(c.get(19, 22), GLASS.argb());
    }

    #[test]
    fn a_tile_icon_grows_with_the_text() {
        let icons = Icons::new();
        let small = icons.get(Kind::Headphones);
        assert!(matches!(icons.tile(Kind::Headphones, TextUnits::ONE), Cow::Borrowed(_)));
        let big = icons.tile(Kind::Headphones, TextUnits::new(22, 11));
        assert_eq!((big.width, big.height), (64, 64));
        for (x, y) in [(0, 0), (10, 12), (16, 16), (31, 31)] {
            assert_eq!(big.get(2 * x + 1, 2 * y + 1), small.get(x, y), "({x}, {y})");
        }
    }
}
