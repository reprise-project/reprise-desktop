//! Reprise Glass's Alt+Tab panel. Layout and hit test are the shared ones in `crate::switcher`,
//! given Glass's [`GRID`]; this module draws the [`PANEL`] parts, the boxes and the panel.

use super::Settings;
use super::panel::{self, Corners, Ends, Fade, LightBox, Panel, Shadow};
use crate::raster::{Canvas, Insets, Rect};
use crate::style::{GlowMask, Layout, Part, PartImage, State, Style};
use crate::switcher::{Grid, ICON_PX, SwitcherLayout, ThumbCell, badge};
use crate::text::TextRenderer;
use crate::theme::Color;

pub const GRID: Grid = Grid {
    cell: (144, 85),
    row_gap: 8,
    pad: Insets::new(8, 45, 8, 8),
    title_baseline: 30,
    title_px: 16,
    picture: Rect::new(11, 8, 122, 69),
    badge: (3, 3),
    max_cols: 7,
    shadow: Insets::new(13, 12, 18, 19),
    corner: &[5, 3, 2, 1, 1],
};

/// The backdrop's streaks show through; the panel adds none.
pub const PANEL: Panel = Panel {
    corners: Corners::Cut { rows: GRID.corner, bottom: true },
    lines: (1.0, 1.0),
    sheen_rows: 0,
    ends: Some(ENDS),
    deepen: 0.0,
    density: 0.0,
    shadow: Some(Shadow {
        margin: GRID.shadow,
        alpha: 200.0,
        sigma: 5.5,
        offset: (1.5, 2.25),
        grow: 3.0,
        radius: 0.0,
    }),
};

const ENDS: Ends =
    Ends { reach: 128.0, slope: 1.2, width: 90.0, fade: (90.0, STRETCHED_ROW as f64) };

/// For `[switcher] style = "icons"`.
pub const ICON_GRID: Grid = Grid { cell: (56, 56), picture: Rect::new(12, 12, 32, 32), ..GRID };

const ICON_H: i32 = ICON_GRID.pad.top + ICON_GRID.cell.1 + ICON_GRID.pad.bottom;

/// As far above the bottom as [`STRETCHED_ROW`] is in a thumbnail panel.
const ICON_STRETCHED_ROW: i32 =
    ICON_H - (GRID.pad.top + GRID.cell.1 + GRID.pad.bottom - STRETCHED_ROW);

/// The sheen eases out above [`ICON_STRETCHED_ROW`].
const ICON_PANEL: Panel =
    Panel { ends: Some(Ends { fade: (60.0, ICON_STRETCHED_ROW as f64), ..ENDS }), ..PANEL };

/// From either end; past it the glass is plain.
const SHEEN_REACH: i32 = 176;

/// The row a taller panel stretches: the end sheens have eased out by it, and the shadow beside it
/// matches every taller row's.
const STRETCHED_ROW: i32 = 122;

/// White lightens the panel's own glass, so a box reads as that glass lit in every colour.
const LIT: Color = Color::rgb(255, 255, 255);
/// Dark, so a box keeps a rim on light glass, where white barely shows.
const RIM: Color = Color::rgb(0, 0, 0);

/// The box round the selected cell.
pub const SELECT: LightBox = LightBox {
    outline: (RIM, 96),
    line: Some(((LIT, 210), (LIT, 170))),
    fill: ((LIT, 112), (LIT, 52)),
    radius: 4.0,
    fade: Fade::Box,
};

/// The box round the hot cell: [`SELECT`] fainter.
pub const HOT: LightBox = LightBox {
    outline: (RIM, 48),
    line: Some(((LIT, 96), (LIT, 96))),
    fill: ((LIT, 24), (LIT, 24)),
    radius: 4.0,
    fade: Fade::Box,
};

/// Round a picture, over its rect grown by 4.
pub const PICTURE_SHADOW: Shadow = Shadow {
    margin: Insets::new(4, 4, 4, 4),
    alpha: 142.0,
    sigma: 1.3,
    offset: (1.0, 1.0),
    grow: 0.8,
    radius: 0.0,
};

/// [`PANEL`] with its shadow, one row of cells tall and [`SHEEN_REACH`] past both sheens wide, so
/// the plain middle column and [`STRETCHED_ROW`] stretch. A canvas narrower than both ends shares
/// them.
pub fn frame_part(s: &Settings, d: i32) -> PartImage {
    let h = GRID.pad.top + GRID.cell.1 + GRID.pad.bottom;
    let fixed = Insets::new(SHEEN_REACH, STRETCHED_ROW, SHEEN_REACH, h - STRETCHED_ROW - 1);
    panel::part(&PANEL, s, 2 * SHEEN_REACH + 1, h, fixed, d)
}

/// [`ICON_PANEL`], as [`frame_part`].
pub fn icon_frame_part(s: &Settings, d: i32) -> PartImage {
    let fixed =
        Insets::new(SHEEN_REACH, ICON_STRETCHED_ROW, SHEEN_REACH, ICON_H - ICON_STRETCHED_ROW - 1);
    panel::part(&ICON_PANEL, s, 2 * SHEEN_REACH + 1, ICON_H, fixed, d)
}

/// A cell tall; the rows between the borders stretch, so the fill keeps its fade.
fn cell_box(b: &LightBox, d: i32) -> PartImage {
    PartImage::new(panel::light_box(b, 9, GRID.cell.1, d), &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(4, 4, 4, 4))
        .at_scale(d)
}

pub fn select_part(d: i32) -> PartImage {
    cell_box(&SELECT, d)
}

pub fn hot_part(d: i32) -> PartImage {
    cell_box(&HOT, d)
}

/// [`PICTURE_SHADOW`] as a ring, clear under the picture, so a picture with see-through parts shows
/// the panel there and not the shadow.
pub fn shadow_part(d: i32) -> PartImage {
    let m = PICTURE_SHADOW.margin;
    let mut ring = panel::shadow(&PICTURE_SHADOW.at(d), 9 * d, 9 * d);
    for y in m.top * d..(m.top + 9) * d {
        for x in m.left * d..(m.left + 9) * d {
            ring.put_raw(x, y, 0);
        }
    }
    PartImage::new(ring, &[State::Normal], Layout::Vertical)
        .sizing(Insets::new(8, 8, 8, 8))
        .outset(m)
        .at_scale(d)
}

/// Rows of the title band the glow leaves alone: the outline and light line.
const GLOW_TOP: i32 = 2;

/// Draws the panel into `canvas`, sized to `layout.canvas()` at `layout.scale`. `cells[0]` is entry
/// `layout.first`; a cell without a picture shows its icon. Mid-glide the selection box lies at
/// `layout.gliding`, under every picture. Live pictures and their badges are the host's.
#[expect(clippy::too_many_arguments)]
pub fn draw(
    canvas: &mut Canvas,
    style: &Style,
    text: &TextRenderer,
    size_px: u32,
    layout: &SwitcherLayout,
    title: &str,
    cells: &[ThumbCell],
    well: Option<&ThumbCell>,
    selected: usize,
    hot: Option<usize>,
) {
    let s = layout.scale.max(1);
    let area = layout.canvas();
    let at = |r: Rect| Rect::new(r.x - area.x, r.y - area.y, r.width, r.height);
    let whole = Rect::new(0, 0, area.width, area.height);
    let frame = if layout.grid.is_some_and(|g| g.cell == ICON_GRID.cell) {
        Part::SwitcherIconFrame
    } else {
        Part::SwitcherFrame
    };
    style.draw(canvas, whole, frame, State::Normal, s);
    let picture = |canvas: &mut Canvas, c: &ThumbCell, well: Rect| match c.picture {
        Some(r) => {
            let r = at(r);
            style.draw(canvas, r, Part::SwitcherShadow, State::Normal, s);
            if let Some(still) = c.still {
                canvas.blit_over(r.x, r.y, still);
            }
        }
        None => {
            if let Some(icon) = c.icon {
                let w = at(well);
                let (iw, ih) = (icon.width as i32, icon.height as i32);
                canvas.blit_over(w.x + (w.width - iw) / 2, w.y + (w.height - ih) / 2, icon);
            }
        }
    };
    if let (Some(r), Some(c)) = (layout.preview, well) {
        picture(canvas, c, r);
    }
    if let Some(r) = layout.gliding {
        style.draw(canvas, at(r), Part::SwitcherSelect, State::Normal, s);
    }
    for (k, (cell, well)) in layout.cells.iter().zip(&layout.wells).enumerate() {
        let i = layout.first + k;
        if i == selected {
            if layout.gliding.is_none() {
                style.draw(canvas, at(*cell), Part::SwitcherSelect, State::Normal, s);
            }
        } else if hot == Some(i) {
            style.draw(canvas, at(*cell), Part::SwitcherHot, State::Normal, s);
        }
        if let Some(c) = cells.get(k) {
            picture(canvas, c, *well);
        }
    }
    draw_panel_title(canvas, style, text, size_px, layout, title);
}

/// Over a panel drawn with an empty title.
pub fn draw_panel_title(
    canvas: &mut Canvas,
    style: &Style,
    text: &TextRenderer,
    size_px: u32,
    layout: &SwitcherLayout,
    title: &str,
) {
    let s = layout.scale.max(1);
    let area = layout.canvas();
    let at = |r: Rect| Rect::new(r.x - area.x, r.y - area.y, r.width, r.height);
    let band = at(layout.field);
    let glass = at(Rect::new(0, 0, layout.rect.width, layout.rect.height)).inset(2 * s);
    let baseline = layout.grid.unwrap_or(GRID).title_baseline * s - area.y;
    let ink = title_ink(style);
    draw_title(canvas, style, ink, text, size_px, band, baseline, glass, title, s);
}

/// The caption's ink, or under High Contrast, whose panels are the face colour, the text colour
/// that goes with it.
pub(super) fn title_ink(style: &Style) -> Color {
    match style.high_contrast {
        true => style.colors.button_text,
        false => style.caption_text.color,
    }
}

/// `title` centred on `band` with its baseline at `baseline`, over the caption's glow, which is
/// clipped to `glass`.
#[expect(clippy::too_many_arguments)]
pub(super) fn draw_title(
    canvas: &mut Canvas,
    style: &Style,
    ink: Color,
    text: &TextRenderer,
    size: u32,
    band: Rect,
    baseline: i32,
    glass: Rect,
    title: &str,
    s: i32,
) {
    let spec = &style.caption_text;
    let title = text.ellipsize(title, band.width, spec.bold, size);
    let w = text.pinned(title.lang).measure(&title.text, spec.bold, size);
    if title.text.is_empty() || w <= 0 || band.height <= 0 {
        return;
    }
    let glow = style.caption_title.glow;
    let reach = glow.map_or(0, |g| (g.reach)(s));
    let x = band.x + (band.width - w) / 2;
    let (mw, mh) = ((w + 2 * reach) as usize, band.height as usize);
    let scratch = Canvas::new(mw as u32, mh as u32);
    let clip = scratch.bounds();
    let mask = |text: &TextRenderer| {
        scratch.clone().ink_coverage(|c, white| {
            text.pinned(title.lang).draw_run(
                c,
                reach,
                baseline - band.y,
                clip,
                &title.text,
                spec.bold,
                white,
                size,
            );
        })
    };
    let colour = text.pinned(title.lang).has_colour(&title.text, spec.bold, size);
    let coverage = mask(text.inked());
    let plain = colour.then(|| mask(text.without_colour()));
    let (mx, my) = (x - reach, band.y);
    if let Some(glow) = glow {
        let alpha = (glow.alpha)(&GlowMask {
            coverage: &coverage,
            width: mw,
            height: mh,
            rows: (((GLOW_TOP * s) as usize).min(mh), mh),
            active: true,
            scale: s,
        });
        canvas.blit_mask(mx, my, mw, mh, &alpha, glow.color, true, glass);
    }
    let letters = plain.as_ref().unwrap_or(&coverage);
    let level = text.contrast();
    crate::text::contrast::ink_mask(canvas, mx, my, mw, mh, letters, ink, level, glass);
    if colour {
        let clip = Rect::new(mx, my, mw as i32, mh as i32).intersect(&glass);
        let colour = text.colour_only();
        colour.pinned(title.lang).draw_run(
            canvas,
            x,
            baseline,
            clip,
            &title.text,
            spec.bold,
            ink,
            size,
        );
    }
}

/// Into a clear `canvas` that goes over the live pictures; each icon lies 3 px past its picture's
/// bottom right.
pub fn draw_badges(canvas: &mut Canvas, layout: &SwitcherLayout, cells: &[ThumbCell]) {
    let s = layout.scale.max(1);
    let area = layout.canvas();
    let grid = layout.grid.unwrap_or(GRID);
    for c in cells {
        let (Some(r), Some(icon)) = (c.picture, c.icon) else {
            continue;
        };
        let (x, y) = badge(&grid, r, ICON_PX * s, s);
        canvas.blit_over(x - area.x, y - area.y, icon);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glass::streak::{self, STREAK_SLOPE};
    use crate::interface::Interface;
    use crate::raster::Rect;
    use crate::theme::Color;

    const PANEL_AT: (i32, i32) = (736, 451);

    #[test]
    fn the_title_grows_with_the_text_and_keeps_clear_of_the_cells() {
        use crate::theme::TextUnits;
        // High Contrast draws no glow, so the rows that change are the letters'.
        let style = crate::glass::style(&crate::glass::Settings {
            contrast: Some(crate::glass::contrast::Contrast::White),
            ..Default::default()
        });
        let text = crate::look::caption_text(&style);
        let mut tall = Vec::new();
        for percent in [100, 150, 200] {
            let rows = [GRID, ICON_GRID].map(|grid| {
                let grid = grid.for_text(TextUnits::new(12 * percent / 100, 12));
                let l = SwitcherLayout::thumbnails(3, 1, Rect::new(0, 0, 1920, 1040), grid);
                let a = l.canvas();
                let panel = |title: &str| {
                    let mut c = Canvas::new(a.width as u32, a.height as u32);
                    let px = grid.title_px;
                    draw(&mut c, &style, &text, px, &l, title, &[], None, 1, None);
                    c
                };
                let (with, without) = (panel("Type"), panel(""));
                let inked: Vec<i32> = (0..a.height)
                    .filter(|&y| (0..a.width).any(|x| with.get(x, y) != without.get(x, y)))
                    .collect();
                let (top, bottom) = (inked[0], inked[inked.len() - 1]);
                let band = l.cells[0].y - a.y;
                assert!(top > 2 - a.y && bottom < band, "{percent}%: {top}..{bottom}");
                bottom - top
            });
            assert_eq!(rows[0], rows[1], "{percent}%: both panels' titles alike");
            tall.push(rows[0]);
        }
        assert!(tall[1] * 10 >= tall[0] * 13, "150% against 100%: {tall:?}");
        assert!(tall[2] * 10 >= tall[0] * 18, "200% against 100%: {tall:?}");
    }

    /// Three entries, cell 1 selected, over grey with the backdrop's streaks.
    fn panel(hot: Option<usize>) -> (Canvas, SwitcherLayout) {
        panel_gliding(hot, |_| None)
    }

    /// `gliding` picks the selection box's rect from the layout.
    fn panel_gliding(
        hot: Option<usize>,
        gliding: impl Fn(&SwitcherLayout) -> Option<Rect>,
    ) -> (Canvas, SwitcherLayout) {
        let theme = crate::interfaces::theme_for(Interface::Glass);
        let style = theme.look.style().unwrap();
        let text = crate::look::caption_text(style);
        let mut l = SwitcherLayout::thumbnails(3, 1, Rect::new(0, 0, 1920, 1040), GRID);
        l.gliding = gliding(&l);
        assert_eq!((l.rect.x, l.rect.y), PANEL_AT);
        let a = l.canvas();
        let mut c = Canvas::new(a.width as u32, a.height as u32);
        c.fill_rect(c.bounds(), Color::rgb(128, 128, 128));
        // The backdrop's streaks lie inside the panel only.
        for y in 0..l.rect.height {
            for x in 0..l.rect.width {
                let (sx, sy) = (x + PANEL_AT.0, y + PANEL_AT.1);
                let u = f64::from(sx) - STREAK_SLOPE * f64::from(sy);
                let px = streak::layer_at(crate::glass::Style::Glass, u, 1.0);
                let keep = f64::from(255 - (px >> 24)) / 255.0;
                let ch =
                    |shift: u32| (f64::from((px >> shift) & 0xFF) + 128.0 * keep).round() as u8;
                c.put_raw(x - a.x, y - a.y, Color::rgb(ch(16), ch(8), ch(0)).argb());
            }
        }
        let pic = |k: usize, dx: i32, w: i32| {
            let r = l.cells[k];
            Some(Rect::new(r.x + dx, r.y + 8, w, 69))
        };
        let shown = [
            ThumbCell { icon: None, picture: pic(0, 14, 116), still: None },
            ThumbCell { icon: None, picture: pic(1, 14, 116), still: None },
            ThumbCell { icon: None, picture: pic(2, 11, 122), still: None },
        ];
        draw(&mut c, style, &text, 16, &l, "Untitled - Notepad", &shown, None, 1, hot);
        (c, l)
    }

    #[test]
    fn the_title_follows_the_text_contrast() {
        let theme = crate::interfaces::theme_for(Interface::Glass);
        let style = theme.look.style().unwrap();
        crate::text::contrast::assert_follows_contrast("switcher title", |level, ink| {
            let mut style = style.clone();
            style.caption_text.color = ink;
            let text = crate::look::caption_text(&style).with_contrast(level);
            let band = Rect::new(0, 0, 200, 40);
            let mut c = Canvas::new(200, 40);
            c.fill_rect(band, Color::rgb(0x80, 0x80, 0x80));
            draw_title(&mut c, &style, title_ink(&style), &text, 16, band, 26, band, "Notepad", 1);
            c.pixels
        });
    }

    #[test]
    fn the_hot_cell_lightens_and_the_selection_stays() {
        let (plain, l) = panel(None);
        let (hot, _) = panel(Some(2));
        let a = l.canvas();
        let lum = |p: u32| ((p >> 16) & 255) + ((p >> 8) & 255) + (p & 255);
        let c2 = l.cells[2];
        let (x, y) = (c2.x + 3 - a.x, c2.y + c2.height / 2 - a.y);
        assert!(
            lum(hot.get(x, y)) > lum(plain.get(x, y)) + 15,
            "the hover box lightens the cell's glass"
        );
        let c1 = l.cells[1];
        let (x, y) = (c1.x + 3 - a.x, c1.y + 40 - a.y);
        assert_eq!(hot.get(x, y), plain.get(x, y), "the selection box stays");
        let (on_selected, _) = panel(Some(1));
        assert_eq!(
            on_selected.get(c1.x - a.x, c1.y + 40 - a.y),
            plain.get(c1.x - a.x, c1.y + 40 - a.y),
            "the pointer on the selection draws the selection box alone"
        );
    }

    #[test]
    fn the_gliding_selection_box_moves_under_the_pictures_and_lands_as_the_settled_one() {
        let (plain, l) = panel(None);
        let a = l.canvas();
        let (c0, c1) = (l.cells[0], l.cells[1]);
        let (landed, _) = panel_gliding(None, |l| Some(l.cells[1]));
        assert_eq!(landed, plain, "landed, it draws the settled panel");
        let mid = |l: &SwitcherLayout| {
            let c = l.cells[0];
            Some(Rect::new(c.x + c.width / 2, c.y, c.width, c.height))
        };
        let (moving, _) = panel_gliding(None, mid);
        let at = |x: i32, y: i32| (x - a.x, y - a.y);
        let (x, y) = at(c0.x + c0.width / 2 + 3, c0.y + 4);
        assert_ne!(moving.get(x, y), plain.get(x, y), "the box lights the first cell");
        let (x, y) = at(c1.right() - 3, c1.y + 4);
        assert_ne!(moving.get(x, y), plain.get(x, y), "and has left the selected cell's end");
        let (x, y) = at(c0.x + 30, c0.y + 40);
        assert_eq!(moving.get(x, y), plain.get(x, y), "the picture's shadow lies over it");
    }

    fn frame_on(n: usize, grid: Grid) -> (Canvas, SwitcherLayout) {
        let theme = crate::interfaces::theme_for(Interface::Glass);
        let style = theme.look.style().unwrap();
        let text = crate::look::caption_text(style);
        let l = SwitcherLayout::thumbnails(n, 0, Rect::new(0, 0, 1920, 1040), grid);
        let a = l.canvas();
        let mut c = Canvas::new(a.width as u32, a.height as u32);
        draw(&mut c, style, &text, 16, &l, "", &[], None, usize::MAX, None);
        (c, l)
    }

    #[test]
    fn a_large_panel_stretches_plain_glass_between_its_ends() {
        use crate::switcher::Size;
        let (small, ls) = frame_on(7, GRID);
        let (large, ll) = frame_on(7, GRID.sized(Size::Large));
        let grow = ll.rect.height - ls.rect.height;
        assert_eq!(grow, 154 - 85, "one row of Large cells");
        let (sx, lx) = (-ls.canvas().x, -ll.canvas().x);
        let top = -ls.canvas().y;
        for x in 0..SHEEN_REACH + sx {
            for y in 0..top + STRETCHED_ROW {
                assert_eq!(large.get(x, y), small.get(x, y), "the top left, ({x}, {y})");
            }
            for y in top + STRETCHED_ROW + 1..small.height as i32 {
                assert_eq!(large.get(x, y + grow), small.get(x, y), "the bottom left, ({x}, {y})");
            }
        }
        // The right end too, by its distance from the panel's right edge.
        let (sr, lr) = (sx + ls.rect.width, lx + ll.rect.width);
        for d in -SHEEN_REACH..small.width as i32 - sr {
            for y in 0..top + STRETCHED_ROW {
                assert_eq!(large.get(lr + d, y), small.get(sr + d, y), "the top right, ({d}, {y})");
            }
        }
    }

    #[test]
    fn a_panel_of_one_to_three_rows_is_pinned_in_both_grids() {
        let mut got = Vec::new();
        for (name, grid) in [("pictures", GRID), ("icons", ICON_GRID)] {
            for n in [1, 2, 3, 8, 21] {
                let (c, _) = frame_on(n, grid);
                got.push((format!("{n}-cell panel of {name}"), crate::pins::fnv(&c)));
            }
        }
        let red = {
            let mut c = Canvas::new(32, 32);
            c.fill_rect(c.bounds(), Color::rgb(255, 0, 0));
            &*Box::leak(Box::new(c))
        };
        for (name, icon, picture) in [
            ("empty well", None, None),
            ("icon in the well", Some(red), None),
            ("picture in the well", None, Some((2, 13, 396, 223))),
        ] {
            let (c, _) = well_panel(1, |w| ThumbCell {
                icon,
                picture: picture.map(|(x, y, pw, h)| Rect::new(w.x + x, w.y + y, pw, h)),
                still: None,
            });
            got.push((name.to_string(), crate::pins::fnv(&c)));
        }
        crate::pins::check("glass/switcher_panel", &got);
    }

    #[test]
    fn a_panel_at_scale_2_is_its_scale_1_design_twice_over() {
        let style = crate::glass::style(&Settings::default());
        let style2 = style.at_scale(2);
        let text = crate::look::caption_text(&style);
        let one = SwitcherLayout::thumbnails(2, 1, Rect::new(0, 0, 1920, 1040), GRID);
        let two = one.scaled(2);
        let pic = one.cells[0];
        let pic = Rect::new(pic.x + 14, pic.y + 8, 116, 69);
        let cells = [
            ThumbCell { icon: None, picture: Some(pic), still: None },
            ThumbCell { icon: None, picture: None, still: None },
        ];
        let cells2 = [ThumbCell { picture: Some(pic.scaled(2)), ..cells[0] }, cells[1]];
        let draw_at = |st: &Style, l: &SwitcherLayout, cells: &[ThumbCell], size: u32| {
            let a = l.canvas();
            let mut c = Canvas::new(a.width as u32, a.height as u32);
            c.fill_rect(c.bounds(), Color::rgb(128, 128, 128));
            draw(&mut c, st, &text, size, l, "", cells, None, 1, Some(0));
            c
        };
        let a = two.canvas();
        let at = |r: Rect| Rect::new(r.x - a.x, r.y - a.y, r.width, r.height);
        let panel = at(Rect::new(0, 0, two.rect.width, two.rect.height));
        let boxes = [at(two.cells[0]), at(two.cells[1])];
        // The shadow ring against the cleared picture.
        let picture = at(pic.scaled(2));
        panel::assert_twice_over(
            "Alt+Tab",
            &draw_at(&style, &one, &cells, 16),
            &draw_at(&style2, &two, &cells2, 32),
            |x, y| {
                panel::in_corner(panel, 7.0, x, y)
                    || panel::beside(panel, x, y)
                    || panel::beside(picture, x, y)
                    || boxes.iter().any(|&b| panel::in_corner(b, SELECT.radius, x, y))
            },
        );
    }

    /// Three entries, with `well` in the preview well.
    fn well_panel(d: i32, well: impl Fn(Rect) -> ThumbCell<'static>) -> (Canvas, SwitcherLayout) {
        let style = crate::glass::style(&Settings::default()).at_scale(d);
        let text = crate::look::caption_text(&style);
        let area = Rect::new(0, 0, 1024, 728);
        let l = SwitcherLayout::thumbnails_with_well(3, 1, area, ICON_GRID).scaled(d);
        let cell = well(l.preview.unwrap());
        let a = l.canvas();
        let mut c = Canvas::new(a.width as u32, a.height as u32);
        draw(&mut c, &style, &text, 16 * d as u32, &l, "", &[], Some(&cell), 1, None);
        (c, l)
    }

    #[test]
    fn the_well_panel_pins_at_scale_1_and_2() {
        let got: Vec<_> = [1, 2]
            .map(|d| {
                let (c, _) = well_panel(d, |w| ThumbCell {
                    icon: None,
                    picture: Some(Rect::new(w.x + 2, w.y + 13 * d, w.width - 4 * d, 223 * d)),
                    still: None,
                });
                (format!("s{d}"), crate::pins::fnv(&c))
            })
            .into();
        crate::pins::check("glass/switcher_well", &got);
    }

    #[test]
    fn the_title_drawn_alone_over_an_untitled_panel_is_the_panel_drawn_with_it() {
        for d in [1, 2] {
            let style = crate::glass::style(&Settings::default()).at_scale(d);
            let text = crate::look::caption_text(&style);
            let area = Rect::new(0, 0, 1024, 728);
            let l = SwitcherLayout::thumbnails(3, 1, area, GRID).scaled(d);
            let a = l.canvas();
            let size = 16 * d as u32;
            let paint = |title: &str| {
                let mut c = Canvas::new(a.width as u32, a.height as u32);
                c.fill_rect(c.bounds(), Color::rgb(128, 128, 128));
                draw(&mut c, &style, &text, size, &l, title, &[], None, 1, None);
                c
            };
            let mut split = paint("");
            draw_panel_title(&mut split, &style, &text, size, &l, "Untitled - Notepad");
            assert_eq!(split, paint("Untitled - Notepad"), "scale {d}");
            assert_ne!(split, paint(""));
        }
    }

    #[test]
    fn a_gliding_selection_pins_at_scale_1_and_2() {
        let got: Vec<_> = [1, 2]
            .map(|d| {
                let style = crate::glass::style(&Settings::default()).at_scale(d);
                let text = crate::look::caption_text(&style);
                let area = Rect::new(0, 0, 1024, 728);
                let mut l = SwitcherLayout::thumbnails(3, 1, area, ICON_GRID).scaled(d);
                let (c0, c1) = (l.cells[0], l.cells[1]);
                l.gliding = Some(Rect::new((c0.x + c1.x) / 2, c0.y, c0.width, c0.height));
                let a = l.canvas();
                let mut c = Canvas::new(a.width as u32, a.height as u32);
                draw(&mut c, &style, &text, 16 * d as u32, &l, "", &[], None, 1, None);
                (format!("s{d}"), crate::pins::fnv(&c))
            })
            .into();
        crate::pins::check("glass/switcher_glide", &got);
    }

    #[test]
    fn the_selection_and_hot_boxes_pin_at_scale_1_and_2() {
        let got: Vec<_> = [1, 2]
            .into_iter()
            .flat_map(|d| {
                [("select", select_part(d)), ("hot", hot_part(d))]
                    .map(|(name, p)| (format!("{name} s{d}"), crate::pins::fnv(&p.atlas)))
            })
            .collect();
        crate::pins::check("glass/switcher_boxes", &got);
    }

    #[test]
    fn the_selection_and_hot_boxes_read_on_light_and_dark_glass() {
        let style = crate::glass::style(&Settings::default());
        let text = crate::look::caption_text(&style);
        let l = SwitcherLayout::thumbnails(3, 1, Rect::new(0, 0, 1920, 1040), GRID);
        let a = l.canvas();
        for back in [Color::rgb(250, 250, 250), Color::rgb(16, 20, 28)] {
            let paint = |selected: usize, hot: Option<usize>| {
                let mut c = Canvas::new(a.width as u32, a.height as u32);
                c.fill_rect(c.bounds(), back);
                draw(&mut c, &style, &text, 16, &l, "", &[], None, selected, hot);
                c
            };
            let (boxed, plain) = (paint(1, Some(2)), paint(usize::MAX, None));
            // The most a cell's left edge moves a channel at mid-height.
            let edge = |c: &Canvas, other: &Canvas, k: usize| {
                let cell = l.cells[k];
                let y = cell.y + cell.height / 2 - a.y;
                (0..3)
                    .flat_map(|dx| {
                        let (p, q) = (c.get(cell.x + dx - a.x, y), other.get(cell.x + dx - a.x, y));
                        [16, 8, 0]
                            .map(|sh| (((p >> sh) & 255) as i32 - ((q >> sh) & 255) as i32).abs())
                    })
                    .max()
                    .unwrap()
            };
            let what = format!("over {back:?}");
            assert!(edge(&boxed, &plain, 1) >= 40, "{what}: the selection's edge shows");
            assert!(edge(&boxed, &plain, 2) >= 24, "{what}: the hot box's edge shows");
            let sel = l.cells[1];
            let hot = l.cells[2];
            let y = |c: Rect| c.y + c.height / 2 - a.y;
            let diff = (0..3)
                .flat_map(|dx| {
                    let p = boxed.get(sel.x + dx - a.x, y(sel));
                    let q = boxed.get(hot.x + dx - a.x, y(hot));
                    [16, 8, 0].map(|sh| (((p >> sh) & 255) as i32 - ((q >> sh) & 255) as i32).abs())
                })
                .max()
                .unwrap();
            assert!(diff >= 24, "{what}: the selection and the hot box differ: {diff}");
        }
    }

    #[test]
    fn the_picture_shadow_leaves_the_picture_clear() {
        for d in [1, 2] {
            let p = shadow_part(d);
            let m = PICTURE_SHADOW.margin.scaled(d);
            let inside = (m.left + 4 * d, m.top + 4 * d);
            assert_eq!(p.atlas.get(inside.0, inside.1), 0, "x{d}: clear under the picture");
            let below = (m.left + 4 * d, m.top + 9 * d + d);
            assert!(p.atlas.get(below.0, below.1) >> 24 > 40, "x{d}: shadow below it");
        }
    }

    #[test]
    fn the_selection_lights_the_panels_glass_without_colouring_it() {
        let style = crate::glass::style(&Settings::default());
        let text = crate::look::caption_text(&style);
        let l = SwitcherLayout::thumbnails(3, 1, Rect::new(0, 0, 1920, 1040), GRID);
        let a = l.canvas();
        let paint = |selected: usize| {
            let mut c = Canvas::new(a.width as u32, a.height as u32);
            c.fill_rect(c.bounds(), Color::rgb(64, 96, 160));
            draw(&mut c, &style, &text, 16, &l, "", &[], None, selected, None);
            c
        };
        let (lit, plain) = (paint(1), paint(usize::MAX));
        let cell = l.cells[1];
        let (x, y) = (cell.x + 6 - a.x, cell.y + 10 - a.y);
        let ch = |p: u32, sh: u32| ((p >> sh) & 0xFF) as i32;
        let lift: Vec<i32> =
            [16, 8, 0].iter().map(|&sh| ch(lit.get(x, y), sh) - ch(plain.get(x, y), sh)).collect();
        assert!(lift.iter().all(|&d| d > 30), "lighter in every channel: {lift:?}");
        let blue = |p: u32| ch(p, 0) - ch(p, 16);
        assert!(
            blue(lit.get(x, y)) <= blue(plain.get(x, y)),
            "a lift toward white, no bluer than the glass: {lift:?}"
        );
    }
}
