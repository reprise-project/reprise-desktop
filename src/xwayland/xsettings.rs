//! The XSETTINGS X11 programs are told the scale through, beside `Xft.dpi`: GTK reads
//! `Gdk/WindowScalingFactor` and `Gdk/UnscaledDPI` from them before `RESOURCE_MANAGER`. Smithay's
//! window manager owns `_XSETTINGS_S0` and publishes them.

use smithay::xwayland::{X11Wm, xwm::settings::Value};

/// The settings for whole scale `scale`; DPI values are in 1024ths.
pub(super) fn settings(scale: u32) -> [(&'static str, i32); 3] {
    let in_1024ths = |scale| {
        i32::try_from(super::scale::xft_dpi(scale).saturating_mul(1024)).unwrap_or(i32::MAX)
    };
    [
        ("Gdk/UnscaledDPI", in_1024ths(1)),
        (
            "Gdk/WindowScalingFactor",
            i32::try_from(scale).unwrap_or(i32::MAX),
        ),
        ("Xft/DPI", in_1024ths(scale)),
    ]
}

/// Publishes [`settings`] for `scale`, or takes them away for None.
pub(super) fn publish(wm: &mut X11Wm, scale: Option<u32>) {
    let done = match scale {
        Some(scale) => (wm.set_xsettings(
            (settings(scale).into_iter()).map(|(name, v)| (name.to_owned(), Value::Integer(v))),
        ))
        .map_err(|e| e.to_string()),
        None => (wm.remove_xsettings(settings(1).into_iter().map(|(name, _)| name.to_owned())))
            .map_err(|e| e.to_string()),
    };
    if let Err(e) = done {
        log::warn!("XSETTINGS: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_2_is_192_dpi_over_a_96_dpi_unscaled_base() {
        assert_eq!(
            settings(2),
            [
                ("Gdk/UnscaledDPI", 96 * 1024),
                ("Gdk/WindowScalingFactor", 2),
                ("Xft/DPI", 192 * 1024),
            ]
        );
    }
}
