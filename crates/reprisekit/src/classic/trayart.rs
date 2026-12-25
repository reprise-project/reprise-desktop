//! Classic's notification-area pictures: a base picture with badges laid over its corners, drawn by
//! `scripts/classic-tray/build.py` into the strips under `art/icons/classic/`.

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
        for art in crate::trayart::every().into_iter().chain([bell(1, false), bell(7, true)]) {
            for px in [16, 20, 24, 32] {
                got.push((format!("{} {px}", art.id()), crate::pins::fnv(&draw(art, px))));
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
            assert!(reads * 5 >= all * 2, "{px} px: {reads} of {all} pixels read");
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
}
