//! A settings page in a look with page inks ([`crate::style::Style::page`]): a side pane of task
//! links on a pale gradient, a heading over the content, sections titled by a label and a rule
//! instead of a group box, and links underlined only under the pointer. A look without page
//! inks draws none of it and its callers keep their own painters. Rects are in device pixels.

use crate::classic::widgets::draw_label;
use crate::look::Paint;
use crate::look::styled;
use crate::raster::{Canvas, Rect};
use crate::shape;
use crate::style::{PANE_AT, PageInks, Part};
use crate::text::{Align, TextRenderer};
use crate::theme::Color;

/// A heading's size against the body text's.
pub const HEADING_SCALE: (u32, u32) = (4, 3);
/// From a section's label to its rule.
const RULE_GAP: i32 = 6;

pub fn inks(p: &Paint) -> Option<PageInks> {
    p.look.style().and_then(|st| st.page)
}

pub fn heading_px(px: u32) -> u32 {
    px * HEADING_SCALE.0 / HEADING_SCALE.1
}

/// The side pane's ground over `r`, a fresh gradient at the canvas's scale; false, drawing
/// nothing, under a look without page inks.
pub fn draw_pane(c: &mut Canvas, p: &Paint, r: Rect) -> bool {
    let Some(inks) = inks(p) else {
        return false;
    };
    let d = r.scaled(c.scale());
    let h = f64::from(d.height.max(1));
    c.in_device_px(|c| {
        for y in d.y..d.bottom() {
            let t = (f64::from(y - d.y) + 0.5) / h;
            c.fill_rect(Rect::new(d.x, y, d.width, 1), pane_at(&inks, t));
        }
    });
    true
}

/// The pane's colour a fraction `t` of the way down.
fn pane_at(inks: &PageInks, t: f64) -> Color {
    let k = PANE_AT.iter().rposition(|&at| at <= t).unwrap_or(0);
    let Some(&end) = PANE_AT.get(k + 1) else {
        return inks.pane[k];
    };
    let f = (t - PANE_AT[k]) / (end - PANE_AT[k]);
    let (a, b) = (inks.pane[k], inks.pane[k + 1]);
    let mix = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * f).round() as u8;
    Color::rgb(mix(a.r, b.r), mix(a.g, b.g), mix(a.b, b.b))
}

/// The page's heading in `r`, one size up from the body text at `px`.
pub fn draw_heading(
    c: &mut Canvas,
    text: &TextRenderer,
    inks: &PageInks,
    r: Rect,
    label: &str,
    px: u32,
) {
    text.draw(
        c,
        r,
        label,
        false,
        inks.heading,
        Align::Left,
        heading_px(px),
    );
}

/// A section over `group` (a group box's rect): `label` in the window text at `lr`, or a greyed
/// group box caption's ink when not `enabled`, moved to the group's left edge, then a rule across to the group's
/// right edge through the label's middle.
#[expect(clippy::too_many_arguments)]
pub fn draw_section(
    c: &mut Canvas,
    text: &TextRenderer,
    p: &Paint,
    inks: &PageInks,
    group: Rect,
    lr: Rect,
    label: &str,
    enabled: bool,
    px: u32,
) {
    let s = p.s;
    let lr = Rect::new(group.x, lr.y, lr.width, lr.height);
    p.fill_back(c, lr);
    let shown = p.label(label);
    let (text, ink) = match enabled {
        true => (text, p.cs.window_text),
        false => (text.inked(), greyed_heading_ink(p)),
    };
    draw_label(c, text, lr, &shown, false, ink, Align::Left, px, s);
    let from = lr.right() + RULE_GAP * s;
    let y = lr.y + lr.height / 2;
    if from < group.right() {
        c.fill_rect(Rect::new(from, y, group.right() - from, s), inks.rule);
    }
}

/// A greyed section heading's ink: the group box's Disabled text colour, as a greyed group box
/// caption takes.
fn greyed_heading_ink(p: &Paint) -> Color {
    p.look.style().map_or(p.cs.gray_text, |st| {
        styled::disabled_ink(st, Part::GroupBox, p)
    })
}

/// A link's ink: a task's or a content link's, lighter under the pointer, `gray` when dead; a
/// task over a deep pane takes the pane's own inks ([`PageInks::pane_text`]).
pub fn link_ink(inks: &PageInks, task: bool, enabled: bool, hot: bool, gray: Color) -> Color {
    let pane = inks.pane_text.filter(|_| task);
    match (enabled, hot, task) {
        (false, ..) => pane.map_or(gray, |t| t.greyed),
        (true, true, _) => pane.map_or(inks.link_hot, |t| t.task_hot),
        (true, false, true) => inks.task,
        (true, false, false) => inks.link,
    }
}

/// The bullet's width before the open page on a deep pane.
const BULLET: i32 = 5;

/// The bullet before the open page on a deep pane, centred in `r`, drawn at `s` pixels per
/// design pixel on the canvas's own scale.
pub fn draw_bullet(c: &mut Canvas, s: i32, r: Rect, ink: Color) {
    let d = s * c.scale();
    let n = f64::from(BULLET * d) / 2.0;
    let dot = shape::draw(BULLET, BULLET, d, |x, y| {
        shape::scale(shape::premul(ink, 0xFF), shape::ellipse(x, y, n, n, n, n))
    });
    let w = BULLET * s;
    let at = (r.x + (r.width - w) / 2, r.y + (r.height - w) / 2);
    c.blit_over(at.0, at.1, &dot.at_scale(c.scale()));
}

/// A side pane's group label's ink.
pub fn pane_label_ink(inks: &PageInks) -> Color {
    inks.pane_text.map_or(inks.detail, |t| t.label)
}

/// `label` from the left of `r` in `ink`, underlined one row under the baseline when `hot`.
#[expect(clippy::too_many_arguments)]
pub fn draw_link(
    c: &mut Canvas,
    text: &TextRenderer,
    s: i32,
    r: Rect,
    label: &str,
    ink: Color,
    hot: bool,
    px: u32,
) {
    text.draw(c, r, label, false, ink, Align::Left, px);
    if hot && let Some(base) = text.baseline(r, false, px) {
        let w = text.measure(label, false, px);
        c.fill_rect(Rect::new(r.x, base + s, w, s), ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::Interface;
    use crate::interfaces::theme_for;

    #[test]
    fn the_pane_runs_through_its_stops_top_to_bottom() {
        let inks = PageInks::LIGHT;
        assert_eq!(pane_at(&inks, 0.0), inks.pane[0]);
        assert_eq!(pane_at(&inks, 0.17), inks.pane[1]);
        assert_eq!(pane_at(&inks, 1.0), inks.pane[3]);
        let mid = pane_at(&inks, 0.085);
        assert!(mid.g > inks.pane[1].g && mid.g < inks.pane[0].g, "{mid:?}");
    }

    #[test]
    fn only_a_look_with_page_inks_draws_a_pane() {
        for (i, draws) in [
            (Interface::Classic, false),
            (Interface::Blue, false),
            (Interface::Glass, true),
        ] {
            let theme = theme_for(i);
            let mut c = Canvas::new(20, 40);
            c.fill_rect(c.bounds(), Color::rgb(1, 2, 3));
            let all = c.bounds();
            assert_eq!(draw_pane(&mut c, &theme.paint(), all), draws, "{i:?}");
            let untouched = c.get(5, 5) == Color::rgb(1, 2, 3).argb();
            assert_eq!(untouched, !draws, "{i:?}");
        }
    }

    #[test]
    fn a_greyed_section_heading_takes_the_group_boxs_disabled_ink() {
        crate::pins::fonts();
        let mut theme = theme_for(Interface::Glass);
        let red = Color::rgb(0xC0, 0, 0);
        let st = (theme.look.style().unwrap().clone()).with_text_color(
            Part::GroupBox,
            crate::style::State::Disabled,
            red,
        );
        theme.look = crate::paint::Look::Styled(std::sync::Arc::new(st));
        let (p, text) = (theme.paint(), TextRenderer::load(&theme.fonts));
        let mut c = Canvas::new(120, 30);
        let (group, lr) = (Rect::new(2, 2, 110, 26), Rect::new(2, 4, 60, 16));
        let inks = inks(&p).unwrap();
        draw_section(&mut c, &text, &p, &inks, group, lr, "Off", false, 11);
        let reddish = |&v: &u32| (v >> 16 & 0xFF) > 0xB0 && (v >> 8 & 0xFF) < 0x20;
        assert!(c.pixels.iter().any(reddish), "the heading is inked red");
    }

    #[test]
    fn a_task_link_is_the_task_ink_until_the_pointer_lights_it() {
        let inks = PageInks::LIGHT;
        let gray = Color::rgb(0x80, 0x80, 0x80);
        assert_eq!(link_ink(&inks, true, true, false, gray), inks.task);
        assert_eq!(link_ink(&inks, false, true, false, gray), inks.link);
        assert_eq!(link_ink(&inks, true, true, true, gray), inks.link_hot);
        assert_eq!(link_ink(&inks, true, false, true, gray), gray);
    }
}
