//! Blue's notification-area pictures; `scripts/blue-tray/build.py` draws the strips under
//! `art/icons/blue/`.

use crate::trayset::{TraySet, UP, tray_set};

/// A second badge beside the corner one goes above it, clear of the wired picture's plug.
pub(crate) static SET: TraySet = tray_set!("../art/icons/blue/", lock_aside: (0, UP));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_at_scale_1_and_2() {
        let mut got = Vec::new();
        for art in crate::trayart::every() {
            for px in [16, 20, 24, 32] {
                got.push((format!("{} {px}", art.id()), crate::pins::fnv(&SET.draw(art, px))));
            }
        }
        crate::pins::check("blue/trayart", &got);
    }
}
