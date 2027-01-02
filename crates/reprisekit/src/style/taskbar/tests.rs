use std::sync::Arc;

use super::buttons::draw_image_nth;
use super::start::ORB_MARK_SHARE;
use super::*;
use crate::interface::Interface;
use crate::interfaces::theme_for;
use crate::raster::Rect;
use crate::style::{Part, PartImage};
use crate::taskbar::{Edge, TaskEntry, TaskbarCounts};
use crate::theme::Color;

mod bar;
mod buttons;
mod edges;
mod glass_buttons;
mod orb;
mod orb_rows;
mod pager;
mod side;

fn draw_image(canvas: &mut Canvas, p: &PartImage, r: Rect, state: State, s: i32) {
    draw_image_nth(canvas, p, r, state, 0, s);
}

fn clear_start_logo() -> std::sync::Arc<Canvas> {
    Canvas::new(24, 24).into()
}

fn state_with_tasks(titles: &[&str]) -> TaskbarState {
    TaskbarState {
        orb_glow: 100,
        tasks: titles.iter().map(|t| TaskEntry::titled(t)).collect(),
        ..Default::default()
    }
}

/// The whole bar. `theme` is at the scale of `l`.
fn drawn(theme: &Theme, s: &Style, l: &TaskbarLayout, st: &TaskbarState) -> Canvas {
    let text = TextRenderer::load(&theme.fonts);
    let start = TextRenderer::load(&s.start_text.font());
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    draw_taskbar(&mut c, s, theme, &text, &start, l, st);
    c
}

fn draw_glass(s: &Style, st: &TaskbarState) -> (Canvas, TaskbarLayout) {
    let theme = theme_for(Interface::Glass);
    let counts = TaskbarCounts { tasks: st.tasks.len(), ..TaskbarCounts::default() };
    let l = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 1920, true, counts, 60);
    (drawn(&theme, s, &l, st), l)
}

fn solid_icon(c: crate::theme::Color, px: i32) -> Canvas {
    let mut icon = Canvas::new(px as u32, px as u32);
    icon.fill_rect(Rect::new(0, 0, px, px), c);
    icon
}

fn over_grey(px: u32) -> [i32; 3] {
    let a = (px >> 24) as i32;
    [16, 8, 0].map(|sh| ((px >> sh) & 0xFF) as i32 + (255 - a) * 128 / 255)
}

fn over_veil(s: &Style, l: &TaskbarLayout) -> Canvas {
    over_veil_at(s, l, 1)
}

fn label_frame(r: Rect, sc: i32) -> Rect {
    Rect::new(r.x + 3 * sc, r.y, r.width - 6 * sc, r.height)
}

fn pixels(c: &Canvas, r: Rect) -> Vec<u32> {
    (r.y..r.bottom())
        .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
        .map(|(x, y)| c.get(x, y))
        .collect()
}

fn same_columns(a: &Canvas, b: &Canvas, xs: std::ops::Range<i32>) -> Result<(), (i32, i32)> {
    for y in 0..a.height as i32 {
        for x in xs.clone() {
            if a.get(x, y) != b.get(x, y) {
                return Err((x, y));
            }
        }
    }
    Ok(())
}

fn newly_inked(hot: &Canvas, idle: &Canvas, r: Rect, ink: u32) -> i32 {
    (r.y..r.bottom())
        .flat_map(|y| (r.x..r.right()).map(move |x| (x, y)))
        .filter(|&(x, y)| hot.get(x, y) == ink && idle.get(x, y) != ink)
        .count() as i32
}

fn lum(px: u32) -> i32 {
    let [r, g, b] = over_grey(px);
    (r * 299 + g * 587 + b * 114) / 1000
}

fn over_veil_at(s: &Style, l: &TaskbarLayout, sc: i32) -> Canvas {
    let mut c = Canvas::new(l.width as u32, l.height as u32);
    let bar = Rect::new(0, 0, l.width, l.height);
    s.draw(&mut c, bar, Part::Taskbar, State::Normal, sc);
    let (x0, x1) = (l.tasks_x() - 5 * sc, l.tasks_limit() + 7 * sc);
    let row = Rect::new(x0, 0, x1 - x0, l.height);
    s.draw(&mut c, row, Part::LabelRow, State::Normal, sc);
    c
}

#[derive(Clone, Copy, Debug)]
enum Hover {
    None,
    Hot,
    Held,
}

impl Hover {
    fn hot_held(self) -> (Option<usize>, Option<usize>) {
        match self {
            Hover::None => (None, None),
            Hover::Hot => (Some(0), None),
            Hover::Held => (None, Some(0)),
        }
    }
}

#[test]
fn a_lit_attention_button_takes_its_attention_frame_and_a_dark_half_its_rest() {
    use crate::taskbar::Attention;
    for interface in [Interface::Blue, Interface::Glass] {
        let theme = theme_for(interface);
        let s = theme.look.style().unwrap();
        let draw = |attention, active| {
            let mut st = state_with_tasks(&["One", "Two"]);
            st.tasks[0].attention = attention;
            st.tasks[0].active = active;
            let counts = TaskbarCounts { tasks: 2, ..TaskbarCounts::default() };
            let layout = TaskbarLayout::compute(&theme.metrics, &s.taskbar, 1280, true, counts, 60);
            drawn(&theme, s, &layout, &st).pixels
        };
        let rest = draw(Attention::None, false);
        let lit = draw(Attention::FlashOn, false);
        assert_eq!(draw(Attention::FlashOff, false), rest, "{interface:?} dark half");
        assert_eq!(draw(Attention::Steady, false), lit, "{interface:?} steady is lit");
        assert_ne!(lit, rest, "{interface:?} lit differs from rest");
        assert_ne!(lit, draw(Attention::None, true), "{interface:?} lit differs from active");
        assert_eq!(
            draw(Attention::Steady, true),
            draw(Attention::None, true),
            "{interface:?} the focused window's button draws active"
        );
    }
}
