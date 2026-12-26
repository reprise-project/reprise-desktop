//! The shade over a window's client area: black over every window outside the focused window's
//! family with `[windows] dim_inactive`, its look's veil over a hung one (`look::hung_veil`). The
//! black shade is screen only; the veil also shows in every picture of the window.

use std::time::{Duration, Instant};

use reprisekit::anim::{Ease, Tween};

use crate::compositor::State;
use crate::window::WindowId;

pub const FADE: Duration = Duration::from_millis(150);

/// What a shade draws in: a straight colour, and whether it is a hung window's veil, which
/// pictures of the window show too.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tint {
    rgb: [f32; 3],
    veil: bool,
}

/// One window's shade: its alpha on the way to where it heads, in `tint`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shade {
    alpha: Tween,
    tint: Tint,
}

impl Shade {
    pub fn fading(&self, now: Instant) -> bool {
        !self.alpha.settled(now)
    }

    /// Whether anything is new. A shade fading out keeps its tint, and a new tint waits for that;
    /// a zero `fade` also ends one under way.
    pub fn aim(&mut self, tint: Tint, to: f32, now: Instant, fade: Duration) -> bool {
        if fade.is_zero() {
            self.alpha = Tween::at(self.alpha.target());
        }
        let tint = if to == 0.0 { self.tint } else { tint };
        let shown = self.alpha.value(now);
        let (tint, to) = if tint != self.tint && shown > 0.0 && !fade.is_zero() {
            (self.tint, 0.0)
        } else {
            (tint, f64::from(to))
        };
        if to == self.alpha.target() && tint == self.tint {
            return false;
        }
        let from = if tint == self.tint { shown } else { 0.0 };
        self.alpha = Tween::new(from, to, now, fade.as_millis() as u32, Ease::Linear);
        self.tint = tint;
        true
    }

    pub fn veiled(&self) -> bool {
        self.tint.veil
    }

    /// Premultiplied RGBA at `now`.
    pub fn color(&self, now: Instant) -> [f32; 4] {
        let a = self.alpha.value(now) as f32;
        let [r, g, b] = self.tint.rgb;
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

const BLACK: Tint = Tint { rgb: [0.0; 3], veil: false };

/// The tint and alpha `w`'s shade heads for, the focused window's family having root `bright`.
fn target(state: &State, w: WindowId, bright: Option<WindowId>) -> (Tint, f32) {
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
        let veil = Tint { rgb, veil: true };
        return (veil, f32::from(v.alpha) / 255.0);
    }
    if level == 0 || bright == Some(root(state, w)) {
        return (BLACK, 0.0);
    }
    (BLACK, f32::from(level) / 100.0)
}

/// Runs before a frame and on a focus change. A fading shade redraws each frame, with the window's
/// pictures while it is the veil. Fades with `[effects] window_animation`, else snaps.
pub fn frame(state: &mut State) {
    let now = Instant::now();
    let fade = if state.config.effects.window_animation { FADE } else { Duration::ZERO };
    let off = |w: &crate::window::Window| {
        w.dim_shade.alpha.target() == 0.0 && !state.scene.enabled(w.dim) && !w.not_responding
    };
    if state.config.dim_inactive == 0 && state.windows.iter().all(off) {
        return;
    }
    let bright = state.focused.map(|f| root(state, f));
    let targets: Vec<(WindowId, (Tint, f32))> =
        (state.windows.iter()).map(|w| (w.id, target(state, w.id, bright))).collect();
    let mut redraw = Vec::new();
    let mut pictures = Vec::new();
    for (w, (tint, to)) in targets {
        let Some(win) = state.win_mut(w) else {
            continue;
        };
        let was_veiled = win.dim_shade.veiled();
        win.dim_shade.aim(tint, to, now, fade);
        let color = win.dim_shade.color(now);
        let (a, fading) = (color[3], win.dim_shade.fading(now));
        let veiled = win.dim_shade.veiled();
        let (rect, tree) = (win.dim, win.tree);
        // A veil that snaps to the black shade leaves the pictures it was in.
        let was_pictured = was_veiled && state.scene.enabled(rect);
        state.scene.set_in_pictures(rect, veiled);
        let changed = state.scene.rect_color(rect) != Some(color);
        if changed {
            state.scene.rect_set_color(rect, color);
            state.scene.set_enabled(rect, a > 0.0);
        }
        if changed || fading {
            redraw.push(tree.into());
            if veiled || was_pictured {
                pictures.push(w);
            }
        }
    }
    if !redraw.is_empty() {
        state.redraw_nodes(Vec::new(), &redraw);
    }
    for w in pictures {
        state.thumbs_commit(w);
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
        assert_eq!(s.color(t0)[3], 0.0);
        let half = t0 + FADE / 2;
        assert!((s.color(half)[3] - 0.1).abs() < 1e-4);
        assert!(s.fading(half));
        assert!(!s.aim(BLACK, 0.2, half, FADE), "the same target goes on");
        assert!(s.aim(BLACK, 0.0, half, FADE));
        assert!((s.color(half)[3] - 0.1).abs() < 1e-4, "no jump");
        assert_eq!(s.color(half + FADE)[3], 0.0);
        assert!(!s.fading(half + FADE));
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
        let size = h.state.scene.rect_size(h.state.win(b.id).unwrap().dim).unwrap();
        assert_eq!((size.w, size.h), (300, 150), "the client area");
        h.state.focus_window(d.id);
        frame(&mut h.state);
        assert_eq!(shade(&h, a.id), Some(0.2));
        assert_eq!(shade(&h, b.id), None, "a focused dialog keeps its parent bright");
        assert_eq!(shade(&h, d.id), None);
        h.state.set_fullscreen(a.id, true);
        frame(&mut h.state);
        assert_eq!(shade(&h, a.id), None, "full screen stays bright");
        h.state.config.dim_inactive = 0;
        frame(&mut h.state);
        assert_eq!(shade(&h, a.id), None);
    }

    #[test]
    fn a_new_colour_waits_for_the_old_to_fade_out_and_a_fade_out_keeps_its_colour() {
        let t0 = Instant::now();
        let white = Tint { rgb: [1.0; 3], veil: true };
        let mut s = Shade::default();
        s.aim(BLACK, 0.2, t0, FADE);
        let t1 = t0 + FADE;
        assert!(s.aim(white, 0.5, t1, FADE));
        let out = s.color(t1 + FADE / 2);
        assert!((out[3] - 0.1).abs() < 1e-4, "the black fades out first");
        assert_eq!(out[0], 0.0, "still black");
        assert!(!s.aim(white, 0.5, t1 + FADE / 2, FADE), "and goes on");
        let t2 = t1 + FADE;
        assert!(s.aim(white, 0.5, t2, FADE), "then white fades in");
        assert_eq!(s.color(t2 + FADE), [0.5; 4]);
        let t2 = t2 + FADE;
        assert!(s.aim(BLACK, 0.0, t2, FADE));
        let half = s.color(t2 + FADE / 2);
        assert!((half[0] - 0.25).abs() < 1e-4, "half way out");
        assert_eq!(half[0], half[3], "still white");
    }

    #[test]
    fn without_a_fade_a_shade_snaps() {
        let t0 = Instant::now();
        let mut s = Shade::default();
        s.aim(BLACK, 0.3, t0, Duration::ZERO);
        assert_eq!(s.color(t0)[3], 0.3);
        assert!(!s.fading(t0));
        s.aim(BLACK, 0.5, t0, FADE);
        assert!(s.fading(t0));
        assert!(!s.aim(BLACK, 0.5, t0, Duration::ZERO), "fades turned off half way");
        assert_eq!(s.color(t0)[3], 0.5);
    }
}
