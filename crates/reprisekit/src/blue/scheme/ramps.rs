//! Stop positions a ramp has in every scheme; one whose positions differ between schemes keeps them
//! inline in each.

use crate::theme::Color;

pub const fn grad<const N: usize>(at: [f32; N], rgb: [u32; N]) -> [(f32, Color); N] {
    let mut out = [(0.0, Color::rgb(0, 0, 0)); N];
    let mut i = 0;
    while i < N {
        assert!(at[i] >= 0.0 && at[i] <= 1.0, "a stop lies in 0..=1");
        assert!(i == 0 || at[i - 1] < at[i], "stops rise");
        let c = rgb[i];
        out[i] = (at[i], Color::rgb((c >> 16) as u8, (c >> 8) as u8, c as u8));
        i += 1;
    }
    out
}

/// `stops![position: 0xRRGGBB, ...]`, or `stops![ramps::NAME; 0xRRGGBB, ...]` with one colour per
/// shared position.
macro_rules! stops {
    ($at:path; $($rgb:literal),+ $(,)?) => {
        &$crate::blue::scheme::ramps::grad($at, [$($rgb),+])
    };
    ($($at:literal: $rgb:literal),+ $(,)?) => {
        &$crate::blue::scheme::ramps::grad([$($at),+], [$($rgb),+])
    };
}
pub(super) use stops;

pub const FRAME_LEFT_NORMAL_ACROSS: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
pub const CHECK_BOX_NORMAL_DOWN: [f32; 4] = [0.0385, 0.1154, 0.8846, 0.9615];
pub const CHECK_BOX_HOT_DOWN: [f32; 8] =
    [0.0385, 0.1154, 0.1923, 0.2692, 0.7308, 0.8077, 0.8846, 0.9615];
pub const CHECK_BOX_PRESSED_DOWN: [f32; 4] = [0.0385, 0.1154, 0.8846, 0.9615];
pub const CHECK_BOX_NORMAL_CHECKED_DOWN: [f32; 4] = [0.0385, 0.1154, 0.8846, 0.9615];
pub const CHECK_BOX_HOT_CHECKED_DOWN: [f32; 8] =
    [0.0385, 0.1154, 0.1923, 0.2692, 0.7308, 0.8077, 0.8846, 0.9615];
pub const CHECK_BOX_PRESSED_CHECKED_DOWN: [f32; 4] = [0.0385, 0.1154, 0.8846, 0.9615];
pub const CHECK_BOX_NORMAL_MIXED_DOWN: [f32; 4] = [0.0385, 0.1154, 0.8846, 0.9615];
pub const CHECK_BOX_HOT_MIXED_DOWN: [f32; 8] =
    [0.0385, 0.1154, 0.1923, 0.2692, 0.7308, 0.8077, 0.8846, 0.9615];
pub const RADIO_NORMAL_DOWN: [f32; 6] = [0.0385, 0.1154, 0.1923, 0.8077, 0.8846, 0.9615];
pub const RADIO_PRESSED_DOWN: [f32; 7] = [0.0385, 0.1154, 0.1923, 0.5, 0.8077, 0.8846, 0.9615];
pub const RADIO_DISABLED_DOWN: [f32; 1] = [0.0385];
pub const RADIO_NORMAL_CHECKED_DOWN: [f32; 6] = [0.0385, 0.1154, 0.1923, 0.8077, 0.8846, 0.9615];
pub const RADIO_PRESSED_CHECKED_DOWN: [f32; 7] =
    [0.0385, 0.1154, 0.1923, 0.5, 0.8077, 0.8846, 0.9615];
pub const RADIO_DISABLED_CHECKED_DOWN: [f32; 1] = [0.0385];
pub const SCROLL_TRACK_H_NORMAL_ACROSS: [f32; 1] = [0.5];
pub const SCROLL_TRACK_H_PRESSED_ACROSS: [f32; 1] = [0.5];
pub const SCROLL_TRACK_H_DISABLED_ACROSS: [f32; 1] = [0.5];
pub const TAB_ITEM_CHECKED_DOWN: [f32; 4] = [0.0833, 0.1666, 0.1667, 0.9722];
pub const TAB_ITEM_CHECKED_ACROSS: [f32; 1] = [0.0];
pub const TAB_PANE_NORMAL_ACROSS: [f32; 2] = [0.0, 1.0];
pub const PROGRESS_BAR_NORMAL_DOWN: [f32; 7] =
    [0.0263, 0.0789, 0.1316, 0.1842, 0.8684, 0.9211, 0.9737];
pub const TRACKBAR_TRACK_NORMAL_DOWN: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
pub const TRACKBAR_THUMB_DISABLED_ACROSS: [f32; 5] = [0.0455, 0.1364, 0.6818, 0.8636, 0.9545];
pub const TRACKBAR_TRACK_V_NORMAL_ACROSS: [f32; 4] = [0.125, 0.375, 0.625, 0.875];
pub const TRACKBAR_THUMB_V_NORMAL_ACROSS: [f32; 8] =
    [0.0227, 0.0682, 0.1136, 0.1591, 0.8409, 0.8864, 0.9318, 0.9773];
pub const TRACKBAR_THUMB_V_HOT_ACROSS: [f32; 8] =
    [0.0227, 0.0682, 0.1136, 0.1591, 0.8409, 0.8864, 0.9318, 0.9773];
pub const TRACKBAR_THUMB_V_PRESSED_ACROSS: [f32; 8] =
    [0.0227, 0.0682, 0.1136, 0.1591, 0.8409, 0.8864, 0.9318, 0.9773];
pub const SIZE_BOX_NORMAL_DOWN: [f32; 9] =
    [0.0455, 0.1364, 0.2273, 0.4091, 0.5, 0.5909, 0.7727, 0.8636, 0.9545];
pub const TOOLBAR_BUTTON_PRESSED_DOWN: [f32; 6] = [0.0132, 0.0395, 0.0921, 0.8816, 0.9605, 0.9868];
pub const TOOLBAR_BUTTON_CHECKED_DOWN: [f32; 4] = [0.0132, 0.0395, 0.9605, 0.9868];
pub const TOOLBAR_BUTTON_CHECKED_ACROSS: [f32; 4] = [0.0556, 0.1667, 0.8333, 0.9444];
pub const TOOLBAR_BUTTON_CHECKED_HOT_ACROSS: [f32; 5] = [0.0556, 0.1667, 0.6111, 0.8333, 0.9444];
pub const REBAR_BAND_NORMAL_DOWN: [f32; 2] = [0.25, 0.75];
pub const TASK_PANE_NORMAL_DOWN: [f32; 2] = [0.0011, 0.9989];
pub const TASK_GROUP_BODY_NORMAL_ACROSS: [f32; 3] = [0.1667, 0.5, 0.8333];
pub const EXPLORER_BAR_HEADER_NORMAL_ACROSS: [f32; 2] = [0.0025, 0.9975];
pub const PLACES_BAR_NORMAL_DOWN: [f32; 6] = [0.0294, 0.0882, 0.1471, 0.8529, 0.9118, 0.9706];
