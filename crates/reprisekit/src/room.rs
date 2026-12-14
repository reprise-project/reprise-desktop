//! A window or flyout the work area holds shorter than its layout: one stretchy part (a list, a
//! slider's track) gives up height, down to its least, before the rest scrolls or runs off the
//! screen.

/// How much a part `part` tall gives up, down to `least`, for a layout `over` too tall for its
/// room; none when the layout fits.
pub fn give(over: i32, part: i32, least: i32) -> i32 {
    over.clamp(0, (part - least).max(0))
}

#[cfg(test)]
mod tests {
    use super::give;

    #[test]
    fn a_part_gives_what_the_layout_is_over_down_to_its_least() {
        assert_eq!(give(0, 300, 80), 0, "a layout that fits keeps the part");
        assert_eq!(give(-40, 300, 80), 0, "room to spare gives nothing back");
        assert_eq!(give(50, 300, 80), 50);
        assert_eq!(give(500, 300, 80), 220, "the part keeps its least");
        assert_eq!(give(50, 60, 80), 0, "a part under its least gives nothing");
    }
}
