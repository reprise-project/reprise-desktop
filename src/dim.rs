//! The shade over a window's client area. `[windows] dim_inactive` lays a black one over every
//! window outside the focused window's family (its parent chain and their dialogs); a hung
//! window takes its look's veil instead (`look::hung_veil`). Screen only: pictures of one window
//! leave it out.

use std::time::{Duration, Instant};

use crate::compositor::State;
use crate::window::WindowId;

pub const FADE: Duration = Duration::from_millis(150);

/// One window's shade: its alpha fading from `from` to `to` since `since`, in straight colour
/// `rgb`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shade {
    from: f32,
    to: f32,
    since: Option<Instant>,
    rgb: [f32; 3],
}

impl Shade {
    pub fn alpha(&self, now: Instant, fade: Duration) -> f32 {
        let Some(t) = self.since.filter(|_| !fade.is_zero()) else {
            return self.to;
        };
        let k = (now.saturating_duration_since(t).as_secs_f32() / fade.as_secs_f32()).min(1.0);
        self.from + (self.to - self.from) * k
    }

    pub fn fading(&self, now: Instant, fade: Duration) -> bool {
        self.since
            .is_some_and(|t| !fade.is_zero() && now.saturating_duration_since(t) < fade)
    }

    /// Head for `to` in `rgb` from wherever the shade is now; whether anything is new. A shade
    /// fading out keeps its colour, and a new colour waits for the old one to fade out first.
    pub fn aim(&mut self, rgb: [f32; 3], to: f32, now: Instant, fade: Duration) -> bool {
        let rgb = if to == 0.0 { self.rgb } else { rgb };
        let shown = self.alpha(now, fade);
        let (rgb, to) = if rgb != self.rgb && shown > 0.0 && !fade.is_zero() {
            (self.rgb, 0.0)
        } else {
            (rgb, to)
        };
        if to == self.to && rgb == self.rgb {
            return false;
        }
        self.from = if rgb == self.rgb { shown } else { 0.0 };
        self.to = to;
        self.rgb = rgb;
        self.since = Some(now);
        true
    }

    /// Premultiplied RGBA at `now`.
    pub fn color(&self, now: Instant, fade: Duration) -> [f32; 4] {
        let a = self.alpha(now, fade);
        let [r, g, b] = self.rgb;
        [r * a, g * a, b * a, a]
    }
}

fn root(state: &State, w: WindowId) -> WindowId {
    let mut at = w;
    // A parent loop a client made stops at the window count.
    for _ in 0..state.windows.len() {
        match state.parent_window(at) {
            Some(p) => at = p,
            None => break,
        }
    }
    at
}

const BLACK: [f32; 3] = [0.0; 3];

/// The colour (straight) and alpha `w`'s shade heads for, the focused window's family having
/// root `bright`.
fn target(state: &State, w: WindowId, bright: Option<WindowId>) -> ([f32; 3], f32) {
    let level = state.config.dim_inactive;
    let Some(win) = state.win(w) else {
        return (BLACK, 0.0);
    };
    if !win.mapped || win.override_redirect || win.fullscreen {
        return (BLACK, 0.0);
    }
    if win.not_responding {
        let v = reprisekit::look::hung_veil(&state.config.theme);
        let c = |x: u8| f32::from(x) / 255.0;
        let rgb = [c(v.color.r), c(v.color.g), c(v.color.b)];
        return (rgb, f32::from(v.alpha) / 255.0);
    }
    if level == 0 || bright == Some(root(state, w)) {
        return (BLACK, 0.0);
    }
    (BLACK, f32::from(level) / 100.0)
}

/// Before a frame and on a focus change: every shade heads for its target, and the windows whose
/// shade changed redraw, again each frame while one fades. Fades with `[effects]
/// window_animation`, else snaps.
pub fn frame(state: &mut State) {
    let now = Instant::now();
    let fade = if state.config.effects.window_animation {
        FADE
    } else {
        Duration::ZERO
    };
    let off = |w: &crate::window::Window| {
        w.dim_shade.to == 0.0 && !state.scene.enabled(w.dim) && !w.not_responding
    };
    if state.config.dim_inactive == 0 && state.windows.iter().all(off) {
        return;
    }
    let bright = state.focused.map(|f| root(state, f));
    let targets: Vec<(WindowId, ([f32; 3], f32))> = (state.windows.iter())
        .map(|w| (w.id, target(state, w.id, bright)))
        .collect();
    let mut redraw = Vec::new();
    for (w, (rgb, to)) in targets {
        let Some(win) = state.win_mut(w) else {
            continue;
        };
        win.dim_shade.aim(rgb, to, now, fade);
        let color = win.dim_shade.color(now, fade);
        let (a, fading) = (color[3], win.dim_shade.fading(now, fade));
        let (rect, tree) = (win.dim, win.tree);
        if state.scene.rect_color(rect) != Some(color) {
            state.scene.rect_set_color(rect, color);
            state.scene.set_enabled(rect, a > 0.0);
            redraw.push(tree.into());
        } else if fading {
            redraw.push(tree.into());
        }
    }
    if !redraw.is_empty() {
        state.redraw_nodes(Vec::new(), &redraw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shade_fades_linearly_and_turns_back_from_where_it_is() {
        let t0 = Instant::now();
        let mut s = Shade::default();
        assert!(s.aim(BLACK, 0.2, t0, FADE));
        assert_eq!(s.alpha(t0, FADE), 0.0);
        let half = t0 + FADE / 2;
        assert!((s.alpha(half, FADE) - 0.1).abs() < 1e-4);
        assert!(s.fading(half, FADE));
        assert!(!s.aim(BLACK, 0.2, half, FADE), "the same target goes on");
        assert!(s.aim(BLACK, 0.0, half, FADE));
        assert!((s.alpha(half, FADE) - 0.1).abs() < 1e-4, "no jump");
        assert_eq!(s.alpha(half + FADE, FADE), 0.0);
        assert!(!s.fading(half + FADE, FADE));
    }

    fn shade(h: &crate::harness::Harness, w: WindowId) -> Option<f32> {
        let win = h.state.win(w).expect("the window");
        (h.state.scene.enabled(win.dim)).then(|| h.state.scene.rect_color(win.dim).unwrap()[3])
    }

    #[test]
    fn every_window_but_the_focused_family_takes_the_shade() {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "a", 200, 100);
        let b = h.map_toplevel(&mut c, "b", 300, 150);
        let d = h.map_dialog(&mut c, "b", Some(b), "", (120, 80));
        h.state.focus_window(a.id);
        frame(&mut h.state);
        for w in [a.id, b.id, d.id] {
            assert_eq!(shade(&h, w), None, "0 draws no shade");
        }
        h.state.config.dim_inactive = 20;
        frame(&mut h.state);
        assert_eq!(shade(&h, a.id), None, "the focused window is untouched");
        assert_eq!(shade(&h, b.id), Some(0.2));
        assert_eq!(shade(&h, d.id), Some(0.2));
        let size = h
            .state
            .scene
            .rect_size(h.state.win(b.id).unwrap().dim)
            .unwrap();
        assert_eq!((size.w, size.h), (300, 150), "the client area");
        h.state.focus_window(d.id);
        frame(&mut h.state);
        assert_eq!(shade(&h, a.id), Some(0.2));
        assert_eq!(
            shade(&h, b.id),
            None,
            "a focused dialog keeps its parent bright"
        );
        assert_eq!(shade(&h, d.id), None);
        h.state.set_fullscreen(a.id, true);
        frame(&mut h.state);
        assert_eq!(shade(&h, a.id), None, "full screen stays bright");
        h.state.config.dim_inactive = 0;
        frame(&mut h.state);
        assert_eq!(shade(&h, a.id), None);
    }

    #[test]
    fn a_hung_window_pins_in_every_look_at_scale_1_and_2() {
        use reprisekit::frame::{Chrome, FrameGeometry, FrameState, Glow};
        use reprisekit::interface::Interface;
        use reprisekit::raster::{Canvas, Rect};
        use reprisekit::theme::Color;
        reprisekit::pins::fonts();
        let title = reprisekit::tr!("win-not-responding", title = "Notes");
        let mut got = Vec::new();
        for i in [Interface::Classic, Interface::Blue, Interface::Glass] {
            let base = reprisekit::interfaces::theme_for(i);
            let text = reprisekit::text::TextRenderer::load(&base.fonts);
            let caption = base.look.style().map(reprisekit::look::caption_text);
            let veil = reprisekit::look::hung_veil(&base);
            for s in [1, 2] {
                let theme = base.scaled(s);
                let g =
                    FrameGeometry::layout(&base.metrics, 220, 60, false, Chrome::WINDOW).scaled(s);
                let (w, h) = g.total;
                let mut c = Canvas::new(w as u32, h as u32);
                c.fill_rect(Rect::new(0, 0, w, h), Color::rgb(0, 128, 128));
                let mut frame = Canvas::new(w as u32, h as u32);
                let state = FrameState {
                    title: &title,
                    active: true,
                    maximized: false,
                    pressed: None,
                    glow: Glow::lit(None),
                    icon: None,
                    tabbed: false,
                };
                let (text, caption) = (
                    text.for_output(s),
                    caption.as_deref().unwrap_or(&text).for_output(s),
                );
                reprisekit::look::draw_frame(&mut frame, &theme, text, caption, &g, &state);
                c.blit_over(0, 0, &frame);
                let client = g.client;
                c.fill_rect(client, Color::rgb(255, 255, 255));
                let ink = Rect::new(client.x + 8 * s, client.y + 8 * s, 40 * s, 10 * s);
                c.fill_rect(ink, Color::rgb(0, 0, 0));
                let [r, g, b, a] = veil.premultiplied().map(|v| (v * 255.0).round() as u32);
                let px = a << 24 | r << 16 | g << 8 | b;
                c.compose_device(client, |_, _| px);
                got.push((format!("{i:?} {s}"), reprisekit::pins::fnv(&c)));
            }
        }
        reprisekit::pins::check_file(
            &reprisekit::crate_dir!().join("tests/pins/hung_window.txt"),
            &got,
        );
    }

    #[test]
    fn a_new_colour_waits_for_the_old_to_fade_out_and_a_fade_out_keeps_its_colour() {
        let t0 = Instant::now();
        let white = [1.0; 3];
        let mut s = Shade::default();
        s.aim(BLACK, 0.2, t0, FADE);
        let t1 = t0 + FADE;
        assert!(s.aim(white, 0.5, t1, FADE));
        let out = s.color(t1 + FADE / 2, FADE);
        assert!((out[3] - 0.1).abs() < 1e-4, "the black fades out first");
        assert_eq!(out[0], 0.0, "still black");
        assert!(!s.aim(white, 0.5, t1 + FADE / 2, FADE), "and goes on");
        let t2 = t1 + FADE;
        assert!(s.aim(white, 0.5, t2, FADE), "then white fades in");
        assert_eq!(s.color(t2 + FADE, FADE), [0.5; 4]);
        let t2 = t2 + FADE;
        assert!(s.aim(BLACK, 0.0, t2, FADE));
        let half = s.color(t2 + FADE / 2, FADE);
        assert!((half[0] - 0.25).abs() < 1e-4, "half way out");
        assert_eq!(half[0], half[3], "still white");
    }

    #[test]
    fn without_a_fade_a_shade_snaps() {
        let t0 = Instant::now();
        let mut s = Shade::default();
        s.aim(BLACK, 0.3, t0, Duration::ZERO);
        assert_eq!(s.alpha(t0, Duration::ZERO), 0.3);
        assert!(!s.fading(t0, Duration::ZERO));
    }
}
