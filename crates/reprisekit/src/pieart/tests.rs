use super::*;
use crate::classic::pie::PALETTE;
use crate::pins::fnv;

const SHARES: [f64; 4] = [0.0, 0.3, 0.75, 1.0];

/// The pins of the pie at each share and both key squares in `pal`, at scale 1 and 2.
pub(crate) fn pie_pins(pal: &Palette, tag: &str) -> Vec<(String, u64)> {
    let mut got = Vec::new();
    for d in [1, 2] {
        for used in SHARES {
            got.push((format!("{tag} {used} {d}"), fnv(&paint(used, pal, d))));
        }
        for slice in [Slice::Used, Slice::Free] {
            got.push((
                format!("{tag} {slice:?} key {d}"),
                fnv(&paint_key(slice, pal, d)),
            ));
        }
    }
    got
}

#[test]
fn the_pie_pins_at_scale_1_and_2() {
    crate::pins::check("pieart/classic", &pie_pins(&PALETTE, "Classic"));
}

#[test]
fn the_pie_is_its_size_with_clear_corners_at_each_scale() {
    for d in [1, 2, 3] {
        let c = paint(0.3, &PALETTE, d);
        assert_eq!(
            (c.width, c.height),
            ((PIE_W * d) as u32, (PIE_H * d) as u32)
        );
        let (w, h) = (PIE_W * d - 1, PIE_H * d - 1);
        for (x, y) in [(0, 0), (w, 0), (0, h), (w, h)] {
            assert_eq!(c.get(x, y) >> 24, 0, "corner ({x}, {y}) at {d} is clear");
        }
    }
}

#[test]
fn the_used_wedge_runs_clockwise_from_three_oclock() {
    let c = paint(0.25, &PALETTE, 1);
    let ry = (PIE_H - DEPTH) / 2;
    let (cx, cy) = (PIE_W / 2, ry);
    let at = |x: i32, y: i32| c.get(x, y) & 0xFF_FF_FF;
    assert_eq!(
        at(cx + 20, cy + 10),
        PALETTE.used.argb() & 0xFF_FF_FF,
        "front right"
    );
    assert_eq!(
        at(cx - 20, cy + 10),
        PALETTE.free.argb() & 0xFF_FF_FF,
        "front left"
    );
    assert_eq!(at(cx, cy - 15), PALETTE.free.argb() & 0xFF_FF_FF, "back");
    let band = 2 * ry + DEPTH / 2;
    assert_eq!(
        at(cx + 30, band),
        PALETTE.used_side.argb() & 0xFF_FF_FF,
        "band right"
    );
    assert_eq!(
        at(cx - 30, band),
        PALETTE.free_side.argb() & 0xFF_FF_FF,
        "band left"
    );
}

#[test]
fn each_share_draws_its_own_pie() {
    let mut seen: Vec<u64> = SHARES
        .iter()
        .map(|&u| fnv(&paint(u, &PALETTE, 1)))
        .collect();
    seen.dedup();
    assert_eq!(seen.len(), SHARES.len());
    assert_eq!(
        fnv(&paint(f64::NAN, &PALETTE, 1)),
        fnv(&paint(0.0, &PALETTE, 1))
    );
}

#[test]
fn the_rim_is_antialiased_at_scale_2() {
    let c = paint(0.3, &PALETTE, 2);
    let partial = c
        .pixels
        .iter()
        .filter(|&&p| (1..255).contains(&(p >> 24)))
        .count();
    assert!(
        partial > 20,
        "{partial} partly covered pixels on the curved edge"
    );
}

/// Whether row `y` of `c`, between `xs`, has an opaque pixel of neither `a` nor `b`.
fn blends_between(c: &Canvas, y: i32, xs: std::ops::Range<i32>, a: Color, b: Color) -> bool {
    let rgb = |c: Color| c.argb() & 0xFF_FF_FF;
    xs.map(|x| c.get(x, y))
        .any(|p| p >> 24 == 0xFF && p & 0xFF_FF_FF != rgb(a) && p & 0xFF_FF_FF != rgb(b))
}

#[test]
fn the_shares_meet_in_blended_pixels_at_scale_2() {
    let c = paint(0.3, &PALETTE, 2);
    let ry = PIE_H - DEPTH;
    let (cx, rx) = (PIE_W, PIE_W);
    assert!(
        blends_between(
            &c,
            ry + 20,
            cx - rx / 2..cx + rx / 2,
            PALETTE.used,
            PALETTE.free
        ),
        "the wedge's edge across the top"
    );
    let band = 2 * ry + DEPTH;
    assert!(
        blends_between(
            &c,
            band,
            4..2 * rx - 4,
            PALETTE.used_side,
            PALETTE.free_side
        ),
        "the split on the band"
    );
}

#[test]
fn a_sliver_of_either_share_still_shows() {
    for d in [1, 2] {
        let pie = |used: f64| fnv(&paint(used, &PALETTE, d));
        assert_ne!(pie(0.001), pie(0.0), "a little used at {d}");
        assert_ne!(pie(0.999), pie(1.0), "a little free at {d}");
        assert_eq!(pie(0.001), pie(MIN_SHARE), "widened to the thinnest share");
    }
}

#[test]
fn a_key_square_is_its_share_inside_a_one_pixel_edge() {
    for d in [1, 2] {
        let c = paint_key(Slice::Free, &PALETTE, d);
        assert_eq!((c.width, c.height), ((KEY * d) as u32, (KEY * d) as u32));
        assert_eq!(c.get(0, 0), PALETTE.edge.argb(), "edge at {d}");
        assert_eq!(
            c.get(d - 1, KEY * d / 2),
            PALETTE.edge.argb(),
            "edge {d} px wide"
        );
        assert_eq!(c.get(d, KEY * d / 2), PALETTE.free.argb(), "inside at {d}");
    }
}
