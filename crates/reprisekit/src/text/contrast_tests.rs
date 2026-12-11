use super::contrast::curve;
use super::lcd_tests::noto;
use super::*;

const BLACK: Color = Color::rgb(0, 0, 0);
const WHITE: Color = Color::rgb(0xFF, 0xFF, 0xFF);
const W: u32 = 170;
const H: u32 = 20;

/// One pixel of `ground` under coverage 128 of `ink` at `level`.
fn half_covered(level: Contrast, ink: Color, ground: u32) -> u32 {
    let mut c = Canvas::new(1, 1);
    c.pixels[0] = ground;
    let all = c.bounds();
    match curve(level, ink) {
        Some(map) => c.blit_mask_mapped(0, 0, 1, 1, &[128], ink, map, all),
        None => c.blit_mask(0, 0, 1, 1, &[128], ink, true, all),
    }
    c.pixels[0]
}

fn red(p: u32) -> u32 {
    (p >> 16) & 0xFF
}

#[test]
fn dark_ink_at_half_coverage_darkens_with_each_level() {
    let at = |level| red(half_covered(level, BLACK, WHITE.argb()));
    let (off, mild, strong) = (at(Contrast::Off), at(Contrast::Mild), at(Contrast::Strong));
    assert!(mild < off, "mild {mild} is darker than off {off}");
    assert!(strong < mild, "strong {strong} is darker than mild {mild}");
}

#[test]
fn white_ink_keeps_its_weight_at_every_level() {
    let black = BLACK.argb();
    let off = red(half_covered(Contrast::Off, WHITE, black));
    for level in [Contrast::Mild, Contrast::Strong] {
        let on = red(half_covered(level, WHITE, black));
        assert!(off.abs_diff(on) <= 2, "{level:?}: {on} within 2 of {off}");
    }
}

#[test]
fn a_clear_pixel_takes_coverage_as_it_is() {
    for level in [Contrast::Mild, Contrast::Strong] {
        assert_eq!(
            half_covered(level, BLACK, 0),
            half_covered(Contrast::Off, BLACK, 0),
            "{level:?}"
        );
    }
}

#[test]
fn the_curve_keeps_clear_and_full_coverage() {
    let map = curve(Contrast::Strong, BLACK).unwrap();
    assert_eq!((map[0], map[255]), (0, 255));
    assert_eq!(curve(Contrast::Off, BLACK), None);
}

/// A canvas filled with `ground`, "Reprise text contrast" drawn on it in `ink` at `level`.
fn line(level: Contrast, ground: Color, ink: Color) -> Canvas {
    let t = noto(true).with_contrast(level);
    let mut c = Canvas::new(W, H);
    c.pixels.fill(ground.argb());
    let rect = Rect::new(2, 0, W as i32 - 4, H as i32);
    t.draw(
        &mut c,
        rect,
        "Reprise text contrast",
        false,
        ink,
        Align::Left,
        12,
    );
    c
}

#[test]
fn contrasted_text_draws_its_pinned_pixels() {
    let (ground, light) = (Color::rgb(0x20, 0x20, 0x20), Color::rgb(0xB0, 0xB0, 0xB0));
    let mut got = Vec::new();
    for (name, level) in [("mild", Contrast::Mild), ("strong", Contrast::Strong)] {
        let dark = line(level, WHITE, BLACK);
        assert_ne!(
            dark.pixels,
            line(Contrast::Off, WHITE, BLACK).pixels,
            "{name}: black on white draws heavier"
        );
        got.push((format!("{name} black on white"), crate::pins::hash(&dark)));
        let light = line(level, ground, light);
        got.push((format!("{name} light on dark"), crate::pins::hash(&light)));
    }
    crate::pins::check("text/contrast", &got);
}
