//! Classic's notification-area pictures: pixel art on a small palette, each body outlined in
//! black and lit from the top left like the 3D chrome. Each is a base picture with badges laid
//! over its corners, all drawn by `scripts/classic-tray/build.py` into the strips under
//! `art/icons/classic/`.

use crate::raster::Canvas;
use crate::trayart::TrayArt;
use crate::trayset::{TraySet, tray_set};

/// A second badge beside the corner one goes to the bottom left, and the moon above a count
/// clears its tag. Both land on whole pixels at 16, 24, 32 and 48 px.
const LEFT: i32 = -6;
const UP: i32 = -8;

pub(crate) static SET: TraySet = tray_set!(
    "../art/icons/classic/",
    lock_aside: (LEFT, 0),
    moon_up: UP,
    pixel_art: true
);

/// `art` in a `px` square.
pub fn draw(art: TrayArt, px: i32) -> Canvas {
    SET.draw(art, px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::art::icons::Strip;

    #[test]
    fn every_state_at_scale_1_and_2() {
        let bell = |unseen, dnd| TrayArt::Bell { unseen, dnd };
        let mut got = Vec::new();
        for art in crate::trayart::every()
            .into_iter()
            .chain([bell(1, false), bell(7, true)])
        {
            for px in [16, 20, 24, 32] {
                got.push((
                    format!("{} {px}", art.id()),
                    crate::pins::fnv(&draw(art, px)),
                ));
            }
        }
        crate::pins::check("classic/trayart", &got);
    }

    #[test]
    fn the_muted_sign_reads_on_a_dark_bar_at_every_size() {
        use crate::theme::Color;
        let dark = Color::rgb(0x2B, 0x2B, 0x2B);
        for px in crate::art::icons::STRIP_PX {
            let sign = SET.badge_mute.at(px as i32);
            let solid = sign.pixels.iter().filter(|&&p| p >> 24 == 0xFF);
            let reads = solid.clone().filter(|&&p| {
                Color::rgb((p >> 16) as u8, (p >> 8) as u8, p as u8).contrast(dark) >= 3.0
            });
            let (reads, all) = (reads.count(), solid.count());
            assert!(
                reads * 5 >= all * 2,
                "{px} px: {reads} of {all} pixels read"
            );
        }
    }

    #[test]
    fn past_48_a_picture_is_a_whole_pixel_enlargement() {
        let grow = |c: &Canvas, k: u32| {
            let side = c.width * k;
            let pixels = (0..side * side)
                .map(|i| c.pixels[((i / side / k) * c.width + (i % side) / k) as usize])
                .collect();
            Canvas::from_pixels(side, side, pixels)
        };
        let all: [&'static Strip; 3] = [&SET.bell, &SET.battery[4], &SET.badge_lock];
        for s in all {
            assert_eq!(s.at(64), grow(&s.at(32), 2), "{s:?} at 64");
            assert_eq!(s.at(96), grow(&s.at(48), 2), "{s:?} at 96");
            assert_eq!(s.at(128), grow(&s.at(32), 4), "{s:?} at 128");
        }
    }

    #[test]
    fn bodies_are_outlined_in_black_and_lit_from_the_top_left() {
        let c = SET.battery[4].at(32);
        let at = |x: i32, y: i32| c.pixels[(y * 32 + x) as usize];
        let (black, white, dark) = (0xFF00_0000, 0xFFFF_FFFF, 0xFF80_8080);
        assert_eq!(at(1, 15), black, "the outline's left edge");
        assert_eq!(at(28, 15), black, "the outline's right edge");
        assert_eq!(at(2, 15), white, "the light on the left");
        assert_eq!(at(27, 15), dark, "the shadow on the right");
    }

    #[test]
    fn the_second_badges_land_on_whole_pixels() {
        for px in [16, 24, 32, 48] {
            for d in [LEFT, UP] {
                assert_eq!(d * px % 16, 0, "{d} 16ths of {px} px");
            }
        }
    }
}
