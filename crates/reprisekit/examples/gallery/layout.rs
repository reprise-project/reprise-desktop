//! Lays pictures of a control out on one page: in rows over a ground, or a row per look beside its
//! name.

use super::blurred_stripes;
use reprisekit::controls::form::{self, Form};
use reprisekit::controls::propsheet::{self, PropSheet};
use reprisekit::look::Paint;
use reprisekit::raster::{Canvas, Rect};
use reprisekit::text::{Align, TextRenderer};
use reprisekit::theme::{Color, FontConfig, Theme};

/// `w` x `h` device px of a flat desktop, a ground for [`grid`] as [`blurred_stripes`] is.
pub fn desktop(w: i32, h: i32) -> Canvas {
    let mut c = Canvas::new(w as u32, h as u32);
    c.fill_rect(c.bounds(), Color::rgb(58, 110, 165));
    c
}

/// `rows` of pictures `gap` device px apart, each column as wide as its widest picture.
pub fn grid(ground: fn(i32, i32) -> Canvas, gap: i32, rows: &[Vec<Canvas>]) -> Canvas {
    let size = |c: &Canvas| (c.width as i32 * c.scale(), c.height as i32 * c.scale());
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<i32> = (0..cols)
        .map(|k| rows.iter().filter_map(|r| r.get(k)).map(|c| size(c).0).max().unwrap_or(0))
        .collect();
    let heights: Vec<i32> =
        rows.iter().map(|r| r.iter().map(|c| size(c).1).max().unwrap_or(0)).collect();
    let across = |sides: &[i32]| gap + sides.iter().map(|side| side + gap).sum::<i32>();
    let mut out = ground(across(&widths), across(&heights));
    let mut y = gap;
    for (row, h) in rows.iter().zip(heights) {
        let mut x = gap;
        for (picture, w) in row.iter().zip(&widths) {
            out.blit_over(x, y, &picture.clone().at_scale(1));
            x += w + gap;
        }
        y += h + gap;
    }
    out
}

/// On the desktop, the pictures of each of `themes` in a row.
pub fn look_rows(
    themes: &[Theme],
    pictures: impl Fn(&Theme, &TextRenderer) -> Vec<Canvas>,
) -> Canvas {
    grid(desktop, 10, &drawn(themes, pictures))
}

/// On the desktop, the pictures of each of `themes` in a column.
pub fn look_columns(
    themes: &[Theme],
    pictures: impl Fn(&Theme, &TextRenderer) -> Vec<Canvas>,
) -> Canvas {
    let mut columns: Vec<_> = drawn(themes, pictures).into_iter().map(Vec::into_iter).collect();
    let rows = std::iter::from_fn(|| {
        let row: Vec<Canvas> = columns.iter_mut().filter_map(Iterator::next).collect();
        (!row.is_empty()).then_some(row)
    });
    grid(desktop, 10, &rows.collect::<Vec<_>>())
}

fn drawn(
    themes: &[Theme],
    pictures: impl Fn(&Theme, &TextRenderer) -> Vec<Canvas>,
) -> Vec<Vec<Canvas>> {
    themes.iter().map(|theme| pictures(theme, &TextRenderer::load(&theme.fonts))).collect()
}

/// Writes `name` in white into `r`, in logical px of a page at scale `s`.
pub fn label(c: &mut Canvas, s: i32, r: Rect, name: &str) {
    let text = TextRenderer::load(&FontConfig::default());
    let white = Color::rgb(0xFF, 0xFF, 0xFF);
    text.draw(c, r.scaled(s), name, true, white, Align::Left, 11 * s as u32);
}

/// Over stripes, a row for each of `looks`: its name in `label_w` logical px, then its pictures at
/// scale `s`.
pub fn named_rows(
    s: i32,
    label_w: i32,
    looks: &[(String, Theme)],
    pictures: impl Fn(&Theme, &TextRenderer) -> Vec<Canvas>,
) -> Canvas {
    let themes: Vec<Theme> = looks.iter().map(|(_, theme)| theme.scaled(s)).collect();
    let rows = drawn(&themes, pictures);
    let gap = 10 * s;
    let w = rows.iter().map(|r| r.iter().map(|c| c.width as i32 + gap).sum::<i32>()).max();
    let h = rows.iter().flatten().map(|c| c.height as i32 + gap).max().unwrap_or(0);
    let mut out = blurred_stripes(label_w * s + w.unwrap_or(0), rows.len() as i32 * h);
    for (i, ((name, _), row)) in looks.iter().zip(&rows).enumerate() {
        let y = i as i32 * h;
        label(&mut out, s, Rect::new(4, y / s + 4, label_w - 8, 16), name);
        let mut x = label_w * s;
        for picture in row {
            out.blit_over(x, y, picture);
            x += picture.width as i32 + gap;
        }
    }
    out
}

/// `size` px at the theme's scale of dialog face with `draw`'s ink on it.
pub fn dialog(
    theme: &Theme,
    (w, h): (i32, i32),
    draw: impl FnOnce(&mut Canvas, &Paint, u32),
) -> Canvas {
    let s = theme.scale.max(1);
    let mut c = Canvas::new((w * s) as u32, (h * s) as u32);
    c.fill_rect(c.bounds(), theme.colors.button_face);
    draw(&mut c, &theme.paint(), theme.fonts.size_px);
    c
}

pub fn form_box(theme: &Theme, text: &TextRenderer, size: (i32, i32), f: &Form) -> Canvas {
    dialog(theme, size, |c, p, px| form::draw(c, text, p, f, true, px))
}

pub fn property_sheet(theme: &Theme, text: &TextRenderer, sheet: &PropSheet) -> Canvas {
    dialog(theme, sheet.size, |c, p, px| propsheet::draw(c, text, p, sheet, true, px))
}
