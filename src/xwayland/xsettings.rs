//! The XSETTINGS X11 programs are told the scale through, beside `Xft.dpi`: GTK reads
//! `Gdk/WindowScalingFactor` and `Gdk/UnscaledDPI` from them before `RESOURCE_MANAGER`. Smithay's
//! window manager owns `_XSETTINGS_S0` and publishes them.

use smithay::xwayland::{X11Wm, xwm::settings::Value};

/// `Gdk/UnscaledDPI` at the base of 96 dpi, in 1024ths.
pub(super) const BASE_UNSCALED: i32 = super::scale::BASE_DPI as i32 * 1024;

/// The settings for whole scale `scale` over `unscaled` dpi; DPI values are in 1024ths.
pub(super) fn settings(scale: u32, unscaled: i32) -> [(&'static str, i32); 3] {
    let scale = i32::try_from(scale).unwrap_or(i32::MAX);
    [
        ("Gdk/UnscaledDPI", unscaled),
        ("Gdk/WindowScalingFactor", scale),
        ("Xft/DPI", unscaled.saturating_mul(scale)),
    ]
}

/// Publishes [`settings`] for `scale` over `unscaled` dpi.
pub(super) fn publish(wm: &mut X11Wm, scale: u32, unscaled: i32) {
    let settings = settings(scale, unscaled).map(|(name, v)| (name.to_owned(), Value::Integer(v)));
    if let Err(e) = wm.set_xsettings(settings.into_iter()) {
        log::warn!("XSETTINGS: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_2_is_192_dpi_over_a_96_dpi_unscaled_base() {
        assert_eq!(
            settings(2, BASE_UNSCALED),
            [
                ("Gdk/UnscaledDPI", 96 * 1024),
                ("Gdk/WindowScalingFactor", 2),
                ("Xft/DPI", 192 * 1024),
            ]
        );
    }
}
