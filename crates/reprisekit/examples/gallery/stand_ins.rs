//! Reprise's own pictures for theme icon names a theme lacks, one row per name at each size a
//! host asks for, on a button-face ground. Writes `target/reprisekit-gallery-stand-ins@<scale>.png`.

use reprisekit::art::standin;
use reprisekit::raster::Canvas;
use reprisekit::theme::Color;

const NAMES: [&str; 16] = [
    "go-previous",
    "go-jump",
    "go-up",
    "edit-cut",
    "edit-copy",
    "edit-delete",
    "folder",
    "user-trash-full",
    "text-x-generic",
    "computer",
    "dialog-error",
    "dialog-warning",
    "dialog-information",
    "audio-speakers",
    "audio-input-microphone",
    "web-browser",
];
const SIZES: [i32; 4] = [16, 20, 24, 32];
const GAP: i32 = 8;

pub fn render(scale: i32) -> Canvas {
    let s = scale.max(1);
    let cell = 32 + GAP;
    let (w, h) = (
        GAP + cell * SIZES.len() as i32,
        GAP + cell * NAMES.len() as i32,
    );
    let mut c = Canvas::with_scale(w as u32, h as u32, s);
    c.fill_rect(c.bounds(), Color::rgb(0xD4, 0xD0, 0xC8));
    for (row, name) in NAMES.iter().enumerate() {
        for (col, &px) in SIZES.iter().enumerate() {
            let (x, y) = (GAP + cell * col as i32, GAP + cell * row as i32);
            c.blit_over(x, y, &standin::draw(&[name], px, s));
        }
    }
    c
}
