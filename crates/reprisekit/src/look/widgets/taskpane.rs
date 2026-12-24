//! The task pane. Rects are in device px.

use crate::look::Paint;
use crate::look::styled;
use crate::metrics::TaskMetrics;
use crate::pointer::Interaction;
use crate::raster::{Canvas, Rect};
use crate::style::{Part, State};
use crate::text::{Align, TextRenderer};
use crate::theme::Color;

/// Classic's chevron: its box's left edge in from the band's right edge, and its top down the band,
/// open (pointing up) and folded.
const CHEVRON_RIGHT: i32 = 18;
const CHEVRON_Y_OPEN: i32 = 7;
const CHEVRON_Y_SHUT: i32 = 8;
/// The columns of an up arrow, top row first; a down arrow is the same rows in reverse.
const CHEVRON: [&[i32]; 4] = [&[3], &[2, 3, 4], &[1, 2, 4, 5], &[0, 1, 5, 6]];
const CHEVRON_W: i32 = 7;

pub fn draw_back(c: &mut Canvas, p: &Paint, r: Rect) {
    if let Some(st) = p.look.style()
        && styled::taskpane::draw_back(st, c, r, p.s)
    {
        return;
    }
    c.fill_rect(r, p.cs.window);
}

/// `r` is the title band. Classic's band and chevron look the same whatever the pointer does.
#[expect(clippy::too_many_arguments)]
pub fn draw_header(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    r: Rect,
    title_r: Rect,
    title: &str,
    open: bool,
    ptr: Interaction,
    px: u32,
) {
    if let Some(st) = p.look.style()
        && styled::taskpane::draw_header(st, c, text, p, r, title_r, title, open, ptr, px)
    {
        return;
    }
    let Paint { cs, s, .. } = *p;
    c.fill_rect(r, cs.button_face);
    text.draw(c, title_r, title, true, cs.button_text, Align::Left, px);
    let dy = if open { CHEVRON_Y_OPEN } else { CHEVRON_Y_SHUT };
    // The chevron grows by whole multiples of its width; a band grown further keeps it centred.
    let n = (p.text.len(CHEVRON_W) / CHEVRON_W).max(1);
    let grown = (r.height - TaskMetrics::CLASSIC.header * n * s).max(0) / 2;
    let cy = r.y + dy * n * s + grown;
    let cx = r.right() - CHEVRON_RIGHT * n * s;
    for k in 0..2 {
        draw_chevron(
            c,
            cx,
            cy + k * CHEVRON.len() as i32 * n * s,
            open,
            cs.button_text,
            n * s,
        );
    }
}

fn draw_chevron(c: &mut Canvas, x: i32, y: i32, up: bool, ink: Color, s: i32) {
    for i in 0..CHEVRON.len() {
        let row = if up { i } else { CHEVRON.len() - 1 - i };
        for dx in CHEVRON[row] {
            c.fill_rect(Rect::new(x + dx * s, y + i as i32 * s, s, s), ink);
        }
    }
}

/// The title band covers where the top border would be.
pub fn draw_body(c: &mut Canvas, p: &Paint, r: Rect) {
    if let Some(st) = p.look.style()
        && styled::taskpane::draw_body(st, c, r, p.s)
    {
        return;
    }
    let Paint { cs, s, .. } = *p;
    c.fill_rect(r, cs.window);
    c.fill_rect(Rect::new(r.x, r.y, s, r.height), cs.button_face);
    c.fill_rect(Rect::new(r.right() - s, r.y, s, r.height), cs.button_face);
    c.fill_rect(Rect::new(r.x, r.bottom() - s, r.width, s), cs.button_face);
}

/// A dead link takes the scheme's grey text in every look.
pub fn link_ink(p: &Paint, enabled: bool, hot: bool) -> Color {
    if !enabled {
        return p.cs.gray_text;
    }
    let state = if hot { State::Hot } else { State::Normal };
    p.look
        .style()
        .and_then(|st| st.text_color(Part::TaskGroupBody, state))
        .unwrap_or(p.cs.window_text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{FontConfig, Theme};

    #[test]
    fn the_classic_chevron_grows_by_whole_steps_with_the_text() {
        let text = TextRenderer::load(&FontConfig::default());
        let inked = |pct: u32| {
            let theme = Theme::default().with_text_size(pct);
            let p = theme.paint();
            let band = Rect::new(0, 0, 185, theme.text.len(TaskMetrics::CLASSIC.header));
            let mut c = Canvas::new(band.width as u32, band.height as u32);
            draw_header(
                &mut c,
                &text,
                &p,
                band,
                band,
                "",
                true,
                Interaction::Idle,
                11,
            );
            let ink = theme.colors.button_text.argb();
            let pts: Vec<(i32, i32)> = (0..c.height as i32)
                .flat_map(|y| (0..c.width as i32).map(move |x| (x, y)))
                .filter(|&(x, y)| c.get(x, y) == ink)
                .collect();
            let xs = pts.iter().map(|p| p.0);
            let ys = pts.iter().map(|p| p.1);
            (
                xs.clone().max().unwrap() - xs.min().unwrap() + 1,
                ys.clone().max().unwrap() - ys.min().unwrap() + 1,
                185 - pts.iter().map(|p| p.0).min().unwrap(),
            )
        };
        assert_eq!(
            inked(100),
            (7, 8, CHEVRON_RIGHT),
            "7x8, 18 px in from the right"
        );
        assert_eq!(inked(150), inked(100), "less than double the text keeps it");
        assert_eq!(inked(200), (14, 16, 2 * CHEVRON_RIGHT));
    }
}
