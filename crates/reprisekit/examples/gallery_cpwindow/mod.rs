//! A Control Panel window's top in a Glass style, light and dark: the nav row with its Control
//! Panel trail over the frame's glass, then the command bar, at rest, a crumb hot, the search
//! holding text and at the row's least width, written to
//! `target/reprisekit-gallery-<style>-cpwindow@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::breadcrumb::{Crumb, Part};
use reprisekit::controls::commandbar::{self, Commandbar, Drop, Item};
use reprisekit::controls::navrow::{self, Focus, NavRow};
use reprisekit::interface::Interface;
use reprisekit::look;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::textedit::{Caret, TextEdit};
use reprisekit::theme::{Color, FontConfig, Theme};

const WINDOW_W: i32 = 600;
const LABEL_W: i32 = 110;

fn trail() -> NavRow {
    let mut nr = NavRow::default();
    let crumb = |label: &str| Crumb {
        label: label.into(),
        target: label.into(),
    };
    let crumbs = ["Control Panel", "Network", "Network Connections"]
        .map(crumb)
        .to_vec();
    nr.crumbs.set_place(crumbs, None, "Network Connections");
    nr.crumbs.leaf = true;
    nr.search.set_cue("Network Connections");
    nr
}

fn bar() -> Commandbar {
    Commandbar {
        left: vec![
            Item::new("Organize", 0).drop(Drop::Menu),
            Item::new("Disable this network device", 1),
            Item::new("View status of this connection", 2),
            Item::new("Repair this connection", 3),
        ],
        ..Commandbar::default()
    }
}

/// Each state's name, row, the part with the keyboard and whether it is at the least width.
fn states() -> Vec<(&'static str, NavRow, Option<Focus>, bool)> {
    let mut hot = trail();
    hot.crumbs.hot = Some(Part::Segment(1));
    let mut typed = trail();
    typed.search.edit = TextEdit::new("wire", false);
    vec![
        ("rest", trail(), None, false),
        ("crumb hot", hot, None, false),
        ("search", typed, Some(Focus::Search), false),
        ("least width", trail(), None, true),
    ]
}

fn looks(style: reprisekit::glass::Style) -> Vec<(String, Theme)> {
    [
        reprisekit::glass::Mode::Light,
        reprisekit::glass::Mode::Dark,
    ]
    .into_iter()
    .map(|mode| {
        let g = reprisekit::glass::Settings {
            mode,
            style,
            ..Default::default()
        };
        let t = interfaces::theme_with(Interface::Glass, Default::default(), false, &g);
        (format!("{style:?} {mode:?}"), t)
    })
    .collect()
}

pub fn render(style: reprisekit::glass::Style, s: i32) -> Canvas {
    let looks = looks(style);
    let states = states();
    let cm0 = looks[0].1.controls();
    let top_h = navrow::height(&cm0) + cm0.rebar.closing + commandbar::height(&cm0);
    let row_h = top_h + 8;
    let col_w = LABEL_W + WINDOW_W + 16;
    let (w, h) = (looks.len() as i32 * col_w, 20 + states.len() as i32 * row_h);
    let mut c = super::blurred_stripes(w * s, h * s);
    let head = TextRenderer::load(&FontConfig::default());
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    for (j, (name, base)) in looks.iter().enumerate() {
        let x0 = j as i32 * col_w;
        let r = Rect::new(x0 + LABEL_W, 2, WINDOW_W, 16).scaled(s);
        head.draw(&mut c, r, name, true, white, Align::Left, 11 * s as u32);
        let one = TextRenderer::load(&base.fonts);
        let theme = base.scaled(s);
        let text = TextRenderer::load(&theme.fonts);
        let p = theme.paint();
        let cm = base.controls();
        for (i, (label, nr, focus, least)) in states.iter().enumerate() {
            let y = 20 + i as i32 * row_h;
            let r = Rect::new(x0 + 4, y + 8, LABEL_W - 8, 16).scaled(s);
            head.draw(&mut c, r, label, true, white, Align::Left, 11 * s as u32);
            let win_w = if *least {
                navrow::min_width(&cm)
            } else {
                WINDOW_W
            };
            let row = Rect::new(0, 0, win_w, navrow::height(&cm));
            let l = navrow::layout(row, &cm);
            let band = Rect::new(x0 + LABEL_W, y, win_w, row.height + cm.rebar.closing);
            look::draw_client_glass(&mut c, &theme, band.scaled(s), band.height * s, false);
            let mut top = Canvas::new((win_w * s) as u32, (top_h * s) as u32);
            let bar_r = Rect::new(
                0,
                row.bottom() + cm.rebar.closing,
                win_w,
                top_h - row.bottom(),
            );
            top.fill_rect(bar_r.scaled(s), theme.colors.window);
            let caret = Caret::new(true, true);
            let px = base.fonts.size_px;
            navrow::draw(&mut top, &text, &p, nr, &l, None, *focus, caret, px, &cm);
            let b = bar();
            let bl = commandbar::layout(&b, bar_r, &one, px, &cm);
            commandbar::draw(&mut top, &text, &p, &b, &bl, theme.fonts.size_px);
            c.blit_over((x0 + LABEL_W) * s, y * s, &top);
        }
    }
    c
}
