//! The picture strip in Glass light and dark, at rest, with a button hot and held, Previous hot,
//! Next held, the round Slide Show button hot and held, the keyboard on Delete, a zoomed picture,
//! one picture in its folder, nothing shown, and narrow enough to keep only Previous, Slide Show
//! and Next, written to `target/reprisekit-gallery-picture-strip@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::picturebar::{self, Button, PictureBar};
use reprisekit::interface::Interface;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::theme::{Color, FontConfig, Theme};

const STRIP_W: i32 = 460;
const NARROW_W: i32 = 220;
const LABEL_W: i32 = 120;
/// Ground above each strip, so the band's top line shows against the picture's ground.
const GROUND_H: i32 = 10;

fn live() -> PictureBar {
    PictureBar {
        live: [true; 9],
        fitted: true,
        ..PictureBar::default()
    }
}

fn states() -> Vec<(&'static str, PictureBar, i32)> {
    let with = |f: &dyn Fn(&mut PictureBar)| {
        let mut b = live();
        f(&mut b);
        b
    };
    vec![
        ("rest", live(), STRIP_W),
        (
            "Zoom In hot",
            with(&|b| b.hot = Some(Button::ZoomIn)),
            STRIP_W,
        ),
        (
            "Zoom In held",
            with(&|b| b.pressed = Some(Button::ZoomIn)),
            STRIP_W,
        ),
        (
            "Previous hot",
            with(&|b| b.hot = Some(Button::Previous)),
            STRIP_W,
        ),
        (
            "Next held",
            with(&|b| b.pressed = Some(Button::Next)),
            STRIP_W,
        ),
        (
            "Slide Show hot",
            with(&|b| b.hot = Some(Button::SlideShow)),
            STRIP_W,
        ),
        (
            "Slide Show held",
            with(&|b| b.pressed = Some(Button::SlideShow)),
            STRIP_W,
        ),
        (
            "keyboard",
            with(&|b| b.focus = Some(Button::Delete)),
            STRIP_W,
        ),
        ("zoomed", with(&|b| b.fitted = false), STRIP_W),
        (
            "one picture",
            with(&|b| {
                b.set_live(Button::Previous, false);
                b.set_live(Button::Next, false);
            }),
            STRIP_W,
        ),
        ("nothing shown", PictureBar::default(), STRIP_W),
        ("narrow", live(), NARROW_W),
    ]
}

fn looks() -> Vec<(String, Theme)> {
    reprisekit::glass::Mode::ALL
        .into_iter()
        .map(|mode| {
            let g = reprisekit::glass::Settings {
                mode,
                ..Default::default()
            };
            let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
            (format!("Glass {mode:?}"), t)
        })
        .collect()
}

pub fn render(s: i32) -> Canvas {
    let looks = looks();
    let states = states();
    let row_h = picturebar::HEIGHT + GROUND_H + 6;
    let col_w = LABEL_W + STRIP_W + 16;
    let (w, h) = (looks.len() as i32 * col_w, 20 + states.len() as i32 * row_h);
    let mut c = super::blurred_stripes(w * s, h * s);
    let head = TextRenderer::load(&FontConfig::default());
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    for (j, (name, base)) in looks.iter().enumerate() {
        let x0 = j as i32 * col_w;
        let r = Rect::new(x0 + LABEL_W, 2, STRIP_W, 16).scaled(s);
        head.draw(&mut c, r, name, true, white, Align::Left, 11 * s as u32);
        let theme = base.scaled(s);
        let p = theme.paint();
        let ground = picturebar::ground(&p).unwrap_or(white);
        for (i, (label, bar, bar_w)) in states.iter().enumerate() {
            let y = 20 + i as i32 * row_h;
            let r = Rect::new(x0 + 4, y + GROUND_H + 22, LABEL_W - 8, 16).scaled(s);
            head.draw(&mut c, r, label, true, white, Align::Left, 11 * s as u32);
            let area = Rect::new(x0 + LABEL_W, y, *bar_w, GROUND_H + picturebar::HEIGHT);
            c.fill_rect(
                Rect::new(area.x, area.y, area.width, GROUND_H).scaled(s),
                ground,
            );
            let l = picturebar::layout(area);
            picturebar::draw(&mut c, &p, bar, &l);
        }
    }
    c
}
