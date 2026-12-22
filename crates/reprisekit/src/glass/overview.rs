use super::switcher::draw_title;
use super::{Material, Settings, tint};
use crate::overview::{Cell, OverviewLayout, title_run};
use crate::raster::{Canvas, Rect};
use crate::shape;
use crate::style::{Part, State, Style};
use crate::text::TextRenderer;
use crate::theme::Color;

/// How much of the screen the dim behind the overview hides.
pub const DIM_ALPHA: f32 = 0.8;
/// The plate under a title, in design pixels: how far it reaches past the icon and text, and its
/// corner radius.
const PLATE_PAD: i32 = 6;
const PLATE_RADIUS: i32 = 4;
const PLATE_ALPHA: u8 = 176;

/// The dim behind the overview (premultiplied RGBA): Smoked glass's colour for `s`'s glass colour.
pub fn dim(s: &Settings) -> [f32; 4] {
    let smoked = Settings {
        material: Material::Smoked,
        ..*s
    };
    let (c, _) = tint::material_glass(&smoked);
    let [r, g, b] = c.map(|v| (v / 255.0) as f32 * DIM_ALPHA);
    [r, g, b, DIM_ALPHA]
}

/// The plate a title in `ink` sits on, so it reads over whatever lies under the dim: the title
/// glow's colour, else white under dark ink and smoke under light.
fn plate_colour(style: &Style) -> Color {
    if let Some(g) = style.caption_title.glow {
        return g.color;
    }
    let c = style.caption_text.color;
    let luma = 299 * u32::from(c.r) + 587 * u32::from(c.g) + 114 * u32::from(c.b);
    match luma < 128_000 {
        true => Color::rgb(255, 255, 255),
        false => tint::SMOKE,
    }
}

/// Draws the plate over `run` (the icon and text, device pixels) of a title `row`.
fn draw_plate(canvas: &mut Canvas, style: &Style, row: Rect, run: (i32, i32), s: i32) {
    let pad = PLATE_PAD * s;
    let plate = Rect::new(run.0 - pad, row.y, run.1 - run.0 + 2 * pad, row.height);
    let (w, h, r) = (
        f64::from(plate.width),
        f64::from(plate.height),
        f64::from(PLATE_RADIUS * s),
    );
    let colour = shape::premul(plate_colour(style), PLATE_ALPHA);
    let mut c = Canvas::new(plate.width.max(0) as u32, plate.height.max(0) as u32);
    for y in 0..plate.height {
        for x in 0..plate.width {
            let cover = shape::rounded(f64::from(x), f64::from(y), w, h, r);
            c.put_raw(x, y, shape::pack(shape::scale(colour, cover)));
        }
    }
    canvas.blit_over(plate.x, plate.y, &c);
}

#[expect(clippy::too_many_arguments)]
pub fn draw(
    canvas: &mut Canvas,
    style: &Style,
    text: &TextRenderer,
    size_px: u32,
    layout: &OverviewLayout,
    cells: &[Cell],
    selected: usize,
    hot: Option<usize>,
) {
    let s = layout.scale.max(1);
    let bold = style.caption_text.bold;
    let whole = canvas.bounds();
    for (i, c) in cells.iter().enumerate().take(layout.cells.len()) {
        let (cell, pic, row) = (layout.cells[i], layout.pictures[i], layout.titles[i]);
        if i == selected {
            style.draw(canvas, cell, Part::SwitcherSelect, State::Normal, s);
        } else if hot == Some(i) {
            style.draw(canvas, cell, Part::SwitcherHot, State::Normal, s);
        }
        match c.picture {
            Some(r) => style.draw(canvas, r, Part::SwitcherShadow, State::Normal, s),
            None => draw_stand_in(canvas, pic, c),
        }
        let (ix, tx, title) = title_run(
            row,
            c.title,
            s,
            c.icon.is_some(),
            |t| text.pinned(t.lang).measure(&t.text, bold, size_px),
            |t, w| text.ellipsize(t, w, bold, size_px),
        );
        let w = text.pinned(title.lang).measure(&title.text, bold, size_px);
        if w > 0 {
            let start = if c.icon.is_some() { ix } else { tx };
            draw_plate(canvas, style, row, (start, tx + w), s);
        }
        if let Some(icon) = c.icon {
            canvas.blit_over(ix, row.y + (row.height - icon.height as i32) / 2, icon);
        }
        let Some(base) = text.baseline(row, bold, size_px) else {
            continue;
        };
        // A band as wide as the text, so `draw_title` centres it where
        // the title row put it.
        let text = text.pinned(title.lang);
        let band = Rect::new(tx, row.y, w, row.height);
        draw_title(
            canvas,
            style,
            style.caption_text.color,
            text,
            size_px,
            band,
            base,
            whole,
            &title.text,
            s,
        );
    }
}

pub(super) fn draw_stand_in(canvas: &mut Canvas, pic: Rect, c: &Cell) {
    if let Some(icon) = c.stand_in.or(c.icon) {
        let (w, h) = (icon.width as i32, icon.height as i32);
        canvas.blit_over(
            pic.x + (pic.width - w) / 2,
            pic.y + (pic.height - h) / 2,
            icon,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::overview::ICON_PX;
    use crate::theme::Color;

    fn sample(selected: usize, hot: Option<usize>) -> (Canvas, OverviewLayout) {
        sample_at(selected, hot, 1)
    }

    /// Three cells (a picture with an icon, an icon alone, a picture alone) at `d` device pixels
    /// per design pixel.
    fn sample_at(selected: usize, hot: Option<usize>, d: i32) -> (Canvas, OverviewLayout) {
        let theme = crate::interfaces::theme_for(Interface::Glass);
        let style = theme.look.style().unwrap();
        let text = crate::look::caption_text(style);
        let l = OverviewLayout::compute(3, Rect::new(0, 0, 1280, 720), 0).scaled(d);
        let px = (ICON_PX * d) as u32;
        let mut icon = Canvas::new(px, px);
        icon.fill_rect(icon.bounds(), Color::rgb(255, 0, 0));
        let cells = [
            Cell {
                title: "Terminal",
                icon: Some(&icon),
                picture: Some(l.pictures[0]),
                stand_in: None,
            },
            Cell {
                title: "Notepad",
                icon: Some(&icon),
                picture: None,
                stand_in: None,
            },
            Cell {
                title: "Explorer",
                icon: None,
                picture: Some(l.pictures[2]),
                stand_in: None,
            },
        ];
        let mut c = Canvas::new(l.area.width as u32, l.area.height as u32);
        let size = style.caption_text.size_px * d as u32;
        draw(&mut c, style, &text, size, &l, &cells, selected, hot);
        (c, l)
    }

    #[test]
    fn a_title_sits_on_a_rounded_plate_reaching_past_its_text() {
        let mut got = Vec::new();
        for d in [1, 2] {
            let (c, l) = sample_at(1, None, d);
            let alpha = |x: i32, y: i32| c.get(x, y) >> 24;
            let row = l.titles[2];
            let mid = row.y + row.height / 2;
            let left = (row.x..row.right())
                .find(|&x| alpha(x, mid) >= u32::from(PLATE_ALPHA))
                .expect("a plate in the title row");
            assert!(
                4 * alpha(left - 1, mid) < alpha(left, mid),
                "@{d}: a sharp side under the glow"
            );
            assert!(
                alpha(left, row.y) < u32::from(PLATE_ALPHA),
                "@{d}: a rounded corner"
            );
            let ink = (left..row.right())
                .find(|&x| {
                    (row.y..row.bottom()).any(|y| c.get(x, y) & 0xFF < 0x40 && alpha(x, y) > 0xC0)
                })
                .expect("the title's ink");
            assert!(ink - left >= PLATE_PAD * d / 2, "@{d}: past the text");
            got.push((format!("@{d}"), crate::pins::hash(&c)));
        }
        crate::pins::check("glass/overview_titles", &got);
    }

    #[test]
    fn the_dim_hides_more_than_the_other_looks_and_takes_the_glass_colour() {
        let sky = Settings::default();
        let d = dim(&sky);
        assert!(d[3] > crate::overview::DIM[3], "{d:?}");
        assert!(d[..3].iter().all(|&v| v <= d[3]), "premultiplied: {d:?}");
        let other = Settings {
            color: tint::SWATCHES[5].color,
            ..sky
        };
        assert_ne!(dim(&other), d, "the glass colour tints it");
    }

    #[test]
    fn the_selected_box_is_stronger_than_the_hot_one() {
        let (c, l) = sample(0, Some(2));
        let alpha = |px: u32| px >> 24;
        let (sel, hot) = (l.cells[0], l.cells[2]);
        let a = alpha(c.get(sel.x + 4, sel.y + sel.height / 2));
        let b = alpha(c.get(hot.x + 4, hot.y + hot.height / 2));
        assert!(a > b && b > 0, "selected {a}, hot {b}");
        assert_eq!(c.get(l.cells[1].x + 4, l.cells[1].y + 40), 0, "no box");
    }

    #[test]
    fn a_picture_casts_a_shadow_and_a_bare_cell_shows_its_icon() {
        let (c, l) = sample(1, None);
        let p = l.pictures[2];
        assert!(c.get(p.right() + 1, p.y + p.height / 2) >> 24 > 0, "shadow");
        let q = l.pictures[1];
        assert_eq!(
            c.get(q.x + q.width / 2, q.y + q.height / 2),
            Color::rgb(255, 0, 0).argb()
        );
    }

    #[test]
    fn the_title_is_inked_in_its_row() {
        let (c, l) = sample(1, None);
        let row = l.titles[0];
        let inked = (row.x..row.right())
            .flat_map(|x| (row.y..row.bottom()).map(move |y| (x, y)))
            .filter(|&(x, y)| c.get(x, y) >> 24 == 0xFF)
            .count();
        assert!(inked > 20, "{inked}");
    }
}
