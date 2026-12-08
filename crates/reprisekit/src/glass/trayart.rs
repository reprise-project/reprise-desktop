//! Glass's notification-area pictures: a near-white body with a crisp dark outline, lit from the
//! top. `scripts/glass-tray/build.py` draws the strips under `art/icons/glass/`.

use crate::raster::Canvas;
use crate::trayart::TrayArt;
use crate::trayset::{TraySet, tray_set};

/// A second badge beside the corner one goes to the bottom left.
const LEFT: i32 = -6;

pub(crate) static SET: TraySet = tray_set!("../art/icons/glass/", lock_aside: (LEFT, 0));

/// `art` in a `px` square.
pub fn draw(art: TrayArt, px: i32) -> Canvas {
    SET.draw(art, px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_at_scale_1_and_2() {
        let mut got = Vec::new();
        for art in crate::trayart::every() {
            for px in [16, 20, 24, 32] {
                got.push((
                    format!("{} {px}", art.id()),
                    crate::pins::fnv(&draw(art, px)),
                ));
            }
        }
        crate::pins::check("glass/trayart", &got);
    }
}
