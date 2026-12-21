//! Page columns in Classic, Blue and Glass light and dark: three pages (the first a stand-in
//! stretched from a picture half its size, one landscape with two Find hits tinted and the
//! current one picked, one that could not be shown) on the look's ground, beside them a
//! thumbnail column with the second entry selected and focused, and an outline tree, written to
//! `target/reprisekit-gallery-page-column@<scale>.png`.

use crate::interfaces;
use reprisekit::controls::pagecolumn;
use reprisekit::controls::treeview::{self, Node, Style, TreeView};
use reprisekit::interface::Interface;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::TextRenderer;
use reprisekit::theme::{Color, Theme};

const SIZES: [(f32, f32); 3] = [(612.0, 792.0), (792.0, 612.0), (612.0, 792.0)];
/// Logical px of one look's band: the pages, then the thumbnails.
const PAGES_W: i32 = 260;
const THUMBS_W: i32 = 120;
const THUMB_SIDE: i32 = 80;
const OUTLINE_W: i32 = 150;

fn looks() -> Vec<Theme> {
    let mut out = vec![
        interfaces::classic(),
        interfaces::theme_for(Interface::Blue),
    ];
    for mode in [
        reprisekit::glass::Mode::Light,
        reprisekit::glass::Mode::Dark,
    ] {
        let g = reprisekit::glass::Settings {
            mode,
            ..Default::default()
        };
        out.push(interfaces::theme_with(
            Interface::Glass,
            Default::default(),
            false,
            &g,
        ));
    }
    out
}

/// A page's picture at `r`'s size: lines of text under a heading.
fn picture(r: Rect, s: i32) -> Canvas {
    let mut c = Canvas::new(r.width.max(1) as u32, r.height.max(1) as u32);
    c.fill_rect(
        Rect::new(8 * s, 8 * s, r.width / 2, 4 * s),
        Color::rgb(0x20, 0x40, 0x80),
    );
    let mut y = 18 * s;
    while y + 2 * s < r.height - 8 * s {
        let w = (r.width - 16 * s) * (if (y / s) % 5 == 3 { 2 } else { 3 }) / 3;
        c.fill_rect(Rect::new(8 * s, y, w, s), Color::rgb(0x40, 0x40, 0x48));
        y += 4 * s;
    }
    c
}

pub fn render(scale: i32) -> Canvas {
    let looks = looks();
    let s = scale;
    let col = pagecolumn::pages(
        &SIZES,
        pagecolumn::Spread::One,
        0.3 * f64::from(s),
        40.0,
        30.0,
    );
    let band = PAGES_W + THUMBS_W + OUTLINE_W;
    let height = (col.size.1 / s).max(SIZES.len() as i32 * 140 + 20);
    let mut c = Canvas::new((band * looks.len() as i32 * s) as u32, (height * s) as u32);
    for (i, theme) in looks.iter().enumerate() {
        let theme = theme.scaled(s);
        let p = theme.paint();
        let text = TextRenderer::load(&theme.fonts);
        let px = theme.fonts.size_px;
        let x0 = i as i32 * band * s;
        c.fill_rect(
            Rect::new(x0, 0, band * s, height * s),
            pagecolumn::ground(&p),
        );
        let dx = x0 + (PAGES_W * s - col.size.0) / 2;
        for (k, r) in col.rects.iter().enumerate() {
            let r = Rect::new(r.x + dx, r.y, r.width, r.height);
            match k {
                2 => pagecolumn::draw_page(
                    &mut c,
                    &p,
                    r,
                    None,
                    Some((&text, "This page couldn't be shown", px)),
                ),
                0 => {
                    let half = Rect::new(0, 0, r.width / 2, r.height / 2);
                    pagecolumn::draw_page(&mut c, &p, r, Some((&picture(half, s), r)), None)
                }
                _ => {
                    pagecolumn::draw_page(&mut c, &p, r, Some((&picture(r, s), r)), None);
                    let line = |row: i32, x: i32, w: i32| {
                        Rect::new(r.x + x * s, r.y + (16 + 4 * row) * s, w * s, 4 * s)
                    };
                    pagecolumn::draw_hits(&mut c, &p, r, &[line(1, 30, 24), line(4, 70, 24)]);
                    pagecolumn::draw_highlight(&mut c, r, &[line(2, 12, 24)]);
                }
            }
        }
        let label_h = pagecolumn::label_height(px, s);
        let thumbs = pagecolumn::thumbs(&SIZES, THUMBS_W * s, THUMB_SIDE * s, label_h, 8 * s);
        let tx = x0 + PAGES_W * s;
        c.fill_rect(
            Rect::new(tx, 0, THUMBS_W * s, height * s),
            theme.colors.window,
        );
        for (k, r) in thumbs.rects.iter().enumerate() {
            let r = Rect::new(r.x + tx, r.y, r.width, r.height);
            let pic = picture(r, s);
            pagecolumn::draw_thumb(
                &mut c,
                &p,
                &text,
                px,
                r,
                &(k + 1).to_string(),
                k == 1,
                k == 1,
                Some((&pic, r)),
            );
        }
        let ox = (tx + THUMBS_W * s) / s;
        let tv = outline();
        let cm = theme.controls();
        let at = Rect::new(ox, 0, OUTLINE_W, height);
        let lay = treeview::layout(&tv, &text, px, at, &cm);
        treeview::draw(&mut c, &text, &p, &tv, &lay, None, px);
    }
    c
}

/// A document outline: a closed chapter, an open one with a section picked, and a page-less entry.
fn outline() -> TreeView {
    let chapter = |title: &str, sections: &[&str], open: bool| Node {
        children: sections.iter().map(|t| Node::new(t, false)).collect(),
        expanded: open,
        ..Node::new(title, !sections.is_empty())
    };
    let mut tv = TreeView::new(
        vec![
            chapter("Cover", &[], false),
            chapter("Getting started", &["Install", "First run"], false),
            chapter("Reference", &["Keys", "Settings"], true),
            Node {
                greyed: true,
                ..Node::new("Index", false)
            },
        ],
        Style::Outline,
    );
    tv.selected = Some(vec![2, 1]);
    tv
}
