//! Windows fading and growing as they open and shrinking as they close, and shrinking into their
//! task button as they minimize and growing back out of it as they restore.
//! The live window takes input from the moment it maps; only its picture
//! waits.

use std::time::Instant;

use reprisescene::{BufferId, Input, TreeId};
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::compositor::{BufferAssignment, SurfaceAttributes, with_states};

use crate::compositor::State;
use crate::glass::{Backdrop, Pane, PaneShape};
use crate::raster::Rect;
use crate::window::WindowId;
use crate::windowstill::Still;

pub fn ease(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

pub fn place(rect: Rect, scale: f64, opening: bool, e: f64) -> (Rect, f32) {
    let k = if opening { e } else { 1.0 - e };
    let s = scale + (1.0 - scale) * k;
    let (w, h) = (
        (rect.width as f64 * s).round() as i32,
        (rect.height as f64 * s).round() as i32,
    );
    let r = Rect::new(
        rect.x + (rect.width - w) / 2,
        rect.y + (rect.height - h) / 2,
        w,
        h,
    );
    (r, k as f32)
}

pub(crate) fn scale_pane(pane: &Pane, from: Rect, to: Rect) -> Pane {
    let kx = f64::from(to.width) / f64::from(from.width.max(1));
    let ky = f64::from(to.height) / f64::from(from.height.max(1));
    let r = |r: Rect| {
        let x = |v: i32| (f64::from(v) * kx).round() as i32;
        let y = |v: i32| (f64::from(v) * ky).round() as i32;
        Rect::new(
            x(r.x),
            y(r.y),
            x(r.right()) - x(r.x),
            y(r.bottom()) - y(r.y),
        )
    };
    Pane {
        shapes: pane
            .shapes
            .iter()
            .map(|s| PaneShape {
                rect: r(s.rect),
                corner: s.corner,
                square_bottom: s.square_bottom,
                square_top: s.square_top,
                square_left: s.square_left,
                square_right: s.square_right,
            })
            .collect(),
        holes: pane.holes.iter().map(|&h| r(h)).collect(),
    }
}

/// `pane` cut to `to`, square on each side the cut moved, without the shapes left empty.
fn clip_pane(pane: Pane, to: Rect) -> Pane {
    Pane {
        shapes: (pane.shapes.into_iter())
            .filter_map(|s| {
                let r = s.rect.intersect(&to);
                (!r.is_empty()).then(|| PaneShape {
                    rect: r,
                    square_left: s.square_left || r.x > s.rect.x,
                    square_top: s.square_top || r.y > s.rect.y,
                    square_right: s.square_right || r.right() < s.rect.right(),
                    square_bottom: s.square_bottom || r.bottom() < s.rect.bottom(),
                    ..s
                })
            })
            .collect(),
        holes: (pane.holes.iter())
            .map(|h| h.intersect(&to))
            .filter(|h| !h.is_empty())
            .collect(),
    }
}

/// Where a minimize's or restore's picture of `rect` stands with `k` of the window showing: at 0
/// on the task button `to`, scaled to fit inside it, and at 1 on `rect`. Its opacity falls slower
/// than its size, so it still shows near the button.
pub fn toward(rect: Rect, to: Rect, k: f64) -> (Rect, f32) {
    let fit = (f64::from(to.width) / f64::from(rect.width.max(1)))
        .min(f64::from(to.height) / f64::from(rect.height.max(1)))
        .min(1.0);
    let s = fit + (1.0 - fit) * k;
    let (w, h) = (
        (f64::from(rect.width) * s).round(),
        (f64::from(rect.height) * s).round(),
    );
    let centre = |at: i32, len: i32| f64::from(at) + f64::from(len) / 2.0;
    let (bx, by) = (centre(to.x, to.width), centre(to.y, to.height));
    let x = bx + (centre(rect.x, rect.width) - bx) * k - w / 2.0;
    let y = by + (centre(rect.y, rect.height) - by) * k - h / 2.0;
    // At least 1x1: the scene draws a 0 destination size at the picture's own size.
    let r = Rect::new(
        x.round() as i32,
        y.round() as i32,
        (w as i32).max(1),
        (h as i32).max(1),
    );
    (r, k.clamp(0.0, 1.0).sqrt() as f32)
}

/// How long a minimize or a restore takes.
const MINIMIZE_MS: u32 = 250;

/// How many windows a bulk minimize or restore animates, the topmost; the rest switch at once.
const BULK_ANIMS: usize = 8;

/// A minimize or restore with `left` of its way to go: `MINIMIZE_MS` cut to that share.
fn scaled_ms(left: f64) -> u32 {
    (f64::from(MINIMIZE_MS) * left.clamp(0.0, 1.0))
        .round()
        .max(1.0) as u32
}

/// Output frames an opening may be passed over in (one still per frame)
/// before it gives up and shows whole.
const WAIT_FRAMES: u32 = 2;

struct Shown {
    tree: TreeId,
    buffer: BufferId,
    backdrop_tree: TreeId,
    glass: Backdrop,
    pane: Option<Pane>,
    rect: Rect,
}

struct Anim {
    window: WindowId,
    still: Option<Shown>,
    opening: bool,
    started: Instant,
    ms: u32,
    scale: f64,
    /// An opening's frame when its still was taken: a move or resize ends it.
    frame: Rect,
    /// A leaving window was its layer's top shown window or minimizing
    /// picture: its still stays there, over the window the focus raises next.
    top: bool,
    /// How much of the window shows at the start: a closing mid-opening, and a
    /// restore mid-minimize, go on from there.
    from: f64,
    /// A minimize's or restore's task button (layout coordinates).
    button: Option<Rect>,
    waited: u32,
}

impl Anim {
    /// How much of the window shows at `now`, from 0 to 1.
    fn shown(&self, now: Instant) -> f64 {
        let ms = f64::from(self.ms.max(1));
        let e = ease(now.saturating_duration_since(self.started).as_secs_f64() * 1000.0 / ms);
        self.at(e)
    }

    /// How much of the window shows `e` of the way through.
    fn at(&self, e: f64) -> f64 {
        match self.opening {
            true => self.from + (1.0 - self.from) * e,
            false => self.from * (1.0 - e),
        }
    }
}

#[derive(Default)]
pub struct WindowAnims {
    list: Vec<Anim>,
    /// Windows whose minimize or restore switches at once for now (`State::quietly`).
    quiet: Vec<WindowId>,
    /// Windows whose minimize asked for a still, which the harness cannot render.
    #[cfg(test)]
    minimize_stills: Vec<WindowId>,
    /// Stills are laid without a picture, so the harness runs the animations through.
    #[cfg(test)]
    blank_stills: bool,
}

impl State {
    pub fn window_opening(&mut self, w: WindowId) {
        if let Some(r) = self.ripple_frame(w) {
            self.water_ring(r);
        }
        let fx = self.config.effects;
        if !fx.opens() || !self.anim_shows(w, false) {
            return;
        }
        let Some((tree, frame)) = self.win(w).map(|x| (x.tree, x.frame_rect())) else {
            return;
        };
        if !self.on_some_output(frame) {
            return;
        }
        self.scene.set_opacity(tree, 0.0);
        self.window_anims.list.push(Anim {
            window: w,
            still: None,
            opening: true,
            started: Instant::now(),
            ms: fx.window_open_ms,
            scale: fx.window_scale,
            frame,
            top: false,
            from: 0.0,
            button: None,
            waited: 0,
        });
        self.schedule_rect(frame);
    }

    /// Called while `w` still shows, with its client's last buffers in place.
    pub fn window_closing(&mut self, w: WindowId) {
        let list = &self.window_anims.list;
        if let Some(i) = list.iter().position(|a| !a.opening && a.window == w) {
            // A window closing as it minimizes takes its picture along.
            if list[i].button.is_some() {
                self.complete_window_anim(i);
            }
            return;
        }
        if let Some(r) = self.ripple_frame(w) {
            self.water_ring(r);
        }
        let from = self.anim_shown(w);
        self.finish_window_anim(w);
        let fx = self.config.effects;
        if !fx.closes() || !self.anim_shows(w, false) || from <= 0.0 {
            return;
        }
        self.window_leaving(w, from, fx.window_close_ms, None);
    }

    /// Called as `w` minimizes, before it hides: its picture shrinks into its task button,
    /// going on from where a restore under way stood.
    pub fn window_minimizing(&mut self, w: WindowId) {
        let from = self.anim_shown(w);
        self.finish_window_anim(w);
        if !self.minimize_animates(w) || from <= 0.0 {
            return;
        }
        let button = self.minimize_target(w);
        self.window_leaving(w, from, scaled_ms(from), Some(button));
    }

    /// Called once `w`, restored, shows again in its layer and place in the stack: its picture
    /// grows back out of its task button, or turns back from where a minimize under way stood.
    pub fn window_restoring(&mut self, w: WindowId) {
        let Some((tree, frame)) = self.win(w).map(|x| (x.tree, x.frame_rect())) else {
            return;
        };
        let now = Instant::now();
        let minimizing = (self.window_anims.list.iter())
            .position(|a| !a.opening && a.window == w && a.button.is_some());
        if !self.minimize_animates(w) {
            if let Some(i) = minimizing {
                self.complete_window_anim(i);
            }
            return;
        }
        if let Some(i) = minimizing {
            let a = &mut self.window_anims.list[i];
            a.from = a.shown(now);
            a.ms = scaled_ms(1.0 - a.from);
            a.opening = true;
            a.started = now;
            a.frame = frame;
            a.top = false;
            // A fullscreen window leaves its layer while minimized: the still follows it back.
            if let (Some(s), Some(layer)) = (a.still.as_ref(), self.scene.parent(tree)) {
                self.scene.reparent(s.tree, layer);
                self.scene.place_above(s.tree, tree);
            }
            self.scene.set_opacity(tree, 0.0);
            self.schedule_rect(frame);
            return;
        }
        if !self.on_some_output(frame) {
            return;
        }
        let button = self.minimize_target(w);
        // Its buffers are there already, so the still is taken now: windows restored together
        // would otherwise wait their turn of one still a frame, and most would just show. One
        // that fails waits for the window's next frame, as an opening does.
        let still = self.lay_still(w);
        let taken = still.is_some();
        self.scene.set_opacity(tree, 0.0);
        self.window_anims.list.push(Anim {
            window: w,
            still,
            opening: true,
            started: now,
            ms: MINIMIZE_MS,
            scale: self.config.effects.window_scale,
            frame,
            top: false,
            from: 0.0,
            button: Some(button),
            waited: 0,
        });
        if taken {
            let i = self.window_anims.list.len() - 1;
            self.step_window_anim(i, 0.0);
        }
        self.schedule_rect(frame.union(&button));
    }

    /// Whether `w`'s minimize or restore animates. A window with an owned window showing (a
    /// dialog) switches at once with it.
    fn minimize_animates(&self, w: WindowId) -> bool {
        self.config.effects.minimize_animation
            && self.anim_shows(w, true)
            && !self.window_anims.quiet.contains(&w)
            && !(self.owned_by(w).iter()).any(|&k| self.win(k).is_some_and(|k| !k.hidden()))
    }

    /// Runs `f` with the minimizes and restores of `windows` switching at once.
    fn quietly(&mut self, windows: Vec<WindowId>, f: impl FnOnce(&mut Self)) {
        let n = self.window_anims.quiet.len();
        self.window_anims.quiet.extend(windows);
        f(self);
        self.window_anims.quiet.truncate(n);
    }

    /// Runs `f`, which ends the peek and then minimizes or restores, with no animation for the
    /// windows the peek has drawn as they end: the minimized one it shows and the ones it hides.
    pub fn after_peek(&mut self, f: impl FnOnce(&mut Self)) {
        let pictured = (self.windows.iter())
            .filter(|x| {
                self.peek.active()
                    && (self.peek.hides(x.id) || (x.minimized && self.scene.enabled(x.tree)))
            })
            .map(|x| x.id)
            .collect();
        self.quietly(pictured, f);
    }

    /// Runs `f`, which minimizes or restores `windows` together: only the `BULK_ANIMS` topmost
    /// animate.
    pub fn bulk_minimize(&mut self, windows: &[WindowId], f: impl FnOnce(&mut Self)) {
        let l = &self.layers;
        let layers = [l.windows, l.on_top, l.popups, l.fullscreen, l.menu];
        let stack: Vec<_> = layers
            .iter()
            .flat_map(|&l| self.scene.children(l))
            .copied()
            .collect();
        let depth = |w| {
            let tree = self.win(w)?.tree.node();
            stack.iter().position(|&t| t == tree)
        };
        let mut rest = windows.to_vec();
        rest.sort_by_key(|&w| std::cmp::Reverse(depth(w)));
        rest.drain(..BULK_ANIMS.min(rest.len()));
        self.quietly(rest, f);
    }

    /// Lays a still of `w` over it and starts it leaving from `from` shown: shrinking toward
    /// the scale for a close, into `button` for a minimize.
    fn window_leaving(&mut self, w: WindowId, from: f64, ms: u32, button: Option<Rect>) {
        let Some((tree, frame)) = self.win(w).map(|x| (x.tree, x.frame_rect())) else {
            return;
        };
        if !self.on_some_output(frame) {
            return;
        }
        // A closing window's picture above it does not count; a minimizing one's does, so a bulk
        // minimize keeps the pictures in the windows' order.
        let top = self.scene.parent(tree).is_some_and(|layer| {
            let children = self.scene.children(layer);
            let mut above = children.iter().rev().take_while(|&&n| n != tree.node());
            !above.any(|&n| {
                (self.windows.iter()).any(|x| x.tree.node() == n && self.scene.enabled(x.tree))
                    || (self.window_anims.list.iter()).any(|a| {
                        a.button.is_some()
                            && !a.opening
                            && a.still.as_ref().is_some_and(|s| s.tree.node() == n)
                    })
            })
        });
        #[cfg(test)]
        if button.is_some() {
            self.window_anims.minimize_stills.push(w);
        }
        let Some(shown) = self.lay_still(w) else {
            return;
        };
        let rect = shown.rect;
        self.window_anims.list.push(Anim {
            window: w,
            still: Some(shown),
            opening: false,
            started: Instant::now(),
            ms,
            scale: self.config.effects.window_scale,
            frame: rect,
            top,
            from,
            button,
            waited: 0,
        });
        let i = self.window_anims.list.len() - 1;
        self.step_window_anim(i, 0.0);
        self.schedule_rect(button.map_or(rect, |b| rect.union(&b)));
    }

    /// Where `w` minimizes to: its task button, else the bottom centre of its screen.
    fn minimize_target(&self, w: WindowId) -> Rect {
        self.task_button_rect(w).unwrap_or_else(|| {
            let b = self.layout_box(self.window_output(w));
            Rect::new(b.x + b.width / 2, b.bottom(), 0, 0)
        })
    }

    /// A commit that takes a mapped window's buffer away unmaps it: its closing
    /// still is laid now, while the last buffer is still there.
    pub fn closing_commit(&mut self, surface: &WlSurface) {
        let Some(w) = self.window_for_surface(surface) else {
            return;
        };
        let removed = with_states(surface, |s| {
            matches!(
                s.cached_state.get::<SurfaceAttributes>().current().buffer,
                Some(BufferAssignment::Removed)
            )
        });
        if removed && self.win(w).is_some_and(|x| x.mapped) {
            self.window_closing(w);
        }
    }

    /// A client that quits without destroying its toplevel has its objects destroyed in no set
    /// order, the `wl_surface` (and with it the surface's textures) often before the
    /// `xdg_toplevel`: a mapped window's surface going takes its closing still first.
    pub fn closing_destroy(&mut self, surface: &WlSurface) {
        if let Some(w) = self.window_for_surface(surface)
            && self.win(w).is_some_and(|x| x.mapped)
        {
            self.window_closing(w);
        }
    }

    fn anim_shown(&self, w: WindowId) -> f64 {
        self.window_anims
            .list
            .iter()
            .find(|a| a.opening && a.window == w)
            .map_or(1.0, |a| {
                if a.still.is_none() {
                    return 0.0;
                }
                a.shown(Instant::now())
            })
    }

    pub fn finish_window_anim(&mut self, w: WindowId) {
        while let Some(i) = self
            .window_anims
            .list
            .iter()
            .position(|a| a.opening && a.window == w)
        {
            self.complete_window_anim(i);
        }
    }

    #[cfg(test)]
    pub fn window_anims_running(&self) -> usize {
        self.window_anims.list.len()
    }

    pub fn finish_window_anims(&mut self) {
        while !self.window_anims.list.is_empty() {
            self.complete_window_anim(0);
        }
    }

    pub fn window_anims_frame(&mut self, output: &Output) {
        let now = Instant::now();
        let mut took = false;
        let mut i = 0;
        while i < self.window_anims.list.len() {
            let a = &self.window_anims.list[i];
            let (w, opening, pending) = (a.window, a.opening, a.still.is_none());
            let ms = a.ms.max(1) as f64;
            let at =
                |a: &Anim| now.saturating_duration_since(a.started).as_secs_f64() * 1000.0 / ms;
            let cut = if opening {
                self.anim_cut_short(i)
            } else {
                // A minimize ends as its window unmaps or comes back by another way.
                self.peek.active()
                    || (a.button.is_some() && !self.win(w).is_some_and(|x| x.mapped && x.minimized))
            };
            if cut {
                self.complete_window_anim(i);
                continue;
            }
            if pending {
                let frame = self.win(w).map_or(Rect::default(), |x| x.frame_rect());
                if !self.touches(output, frame) {
                    if at(&self.window_anims.list[i]) >= 1.0 {
                        self.complete_window_anim(i);
                        continue;
                    }
                    i += 1;
                    continue;
                }
                if took {
                    let a = &mut self.window_anims.list[i];
                    if a.waited >= WAIT_FRAMES {
                        self.complete_window_anim(i);
                        continue;
                    }
                    a.waited += 1;
                    self.schedule_rect(frame);
                    i += 1;
                    continue;
                }
                took = true;
                // The one try: an opening that cannot have its still just
                // shows.
                if !self.take_opening(i, frame) {
                    self.complete_window_anim(i);
                    continue;
                }
            }
            let a = &self.window_anims.list[i];
            let t = at(a);
            if t >= 1.0 {
                self.complete_window_anim(i);
                continue;
            }
            let rect = a.still.as_ref().map_or(a.frame, |s| s.rect);
            let rect = a.button.map_or(rect, |b| rect.union(&b));
            // A step late in the ease may damage nothing; ask anyway, so the end comes.
            self.step_window_anim(i, ease(t));
            self.schedule_rect(rect);
            i += 1;
        }
    }

    fn take_opening(&mut self, i: usize, frame: Rect) -> bool {
        let w = self.window_anims.list[i].window;
        let Some(shown) = self.lay_still(w) else {
            return false;
        };
        let a = &mut self.window_anims.list[i];
        a.still = Some(shown);
        a.started = Instant::now();
        a.frame = frame;
        true
    }

    /// Takes a still of `w` and lays it over the window in its layer, hidden until its first step.
    fn lay_still(&mut self, w: WindowId) -> Option<Shown> {
        #[cfg(test)]
        if self.window_anims.blank_stills {
            let (_, rect, _) = self.still_place(w)?;
            return self.show_still(w, rect);
        }
        let Still { texture, rect } = self.window_still(w)?;
        let shown = self.show_still(w, rect)?;
        if let Some(b) = self.backend.as_ref() {
            self.scene
                .buffer_set_texture(shown.buffer, &b.renderer, texture);
        }
        Some(shown)
    }

    fn show_still(&mut self, w: WindowId, rect: Rect) -> Option<Shown> {
        let win = self.win(w)?;
        let wtree = win.tree;
        let pane = match self.config.theme.glass() {
            Some(g) if crate::glass::wanted(&self.config) && win.has_frame() => {
                let mut p = crate::glass::frame_pane(&win.geom, g.corner, win.maximized);
                let (dx, dy) = (win.x - rect.x, win.y - rect.y);
                for s in &mut p.shapes {
                    s.rect = Rect::new(s.rect.x + dx, s.rect.y + dy, s.rect.width, s.rect.height);
                }
                for h in &mut p.holes {
                    *h = Rect::new(h.x + dx, h.y + dy, h.width, h.height);
                }
                Some(clip_pane(p, Rect::new(0, 0, rect.width, rect.height)))
            }
            _ => None,
        };
        let layer = self.scene.parent(wtree)?;
        let scene = &mut self.scene;
        let tree = scene.tree_create(layer);
        scene.place_above(tree, wtree);
        scene.set_enabled(tree, false);
        // The still holds the frame's art: out of what glass blurs, its own
        // included.
        crate::glass::leave_out(scene, tree);
        let backdrop_tree = scene.tree_create(tree);
        let buffer = scene.buffer_create(tree);
        scene.set_input(buffer, Input::Passthrough);
        Some(Shown {
            tree,
            buffer,
            backdrop_tree,
            glass: Backdrop::new(&self.glass),
            pane,
            rect,
        })
    }

    fn anim_cut_short(&self, i: usize) -> bool {
        let a = &self.window_anims.list[i];
        if !self.anim_shows(a.window, a.button.is_some()) {
            return true;
        }
        let Some(win) = self.win(a.window) else {
            return true;
        };
        a.still.as_ref().is_some_and(|s| {
            win.frame_rect() != a.frame || self.scene.parent(win.tree) != self.scene.parent(s.tree)
        })
    }

    pub(crate) fn ripple_frame(&self, w: WindowId) -> Option<Rect> {
        if !self.ripples_on() {
            return None;
        }
        let x = self.win(w)?;
        let frame = x.frame_rect();
        (x.mapped
            && self.scene.enabled(x.tree)
            && !x.hidden()
            && !x.override_redirect
            && self.on_current_desktop(w)
            && self.on_some_output(frame))
        .then_some(frame)
    }

    /// Whether `w` shows as a window that animates: mapped and enabled on
    /// the desktop shown, not minimized, fullscreen only for a minimize or restore (`fullscreen`),
    /// not an X11 menu or tooltip (override-redirect), and no peek running.
    fn anim_shows(&self, w: WindowId, fullscreen: bool) -> bool {
        self.win(w).is_some_and(|x| {
            x.mapped
                && self.scene.enabled(x.tree)
                && !x.hidden()
                && (fullscreen || !x.fullscreen)
                && !x.override_redirect
                && self.on_current_desktop(w)
        }) && !self.peek.active()
    }

    fn step_window_anim(&mut self, i: usize, e: f64) {
        let a = &self.window_anims.list[i];
        let (scale, opening, w, top, button) = (a.scale, a.opening, a.window, a.top, a.button);
        let k = a.at(e);
        let wtree = self.win(w).map(|x| x.tree);
        let State {
            scene,
            glass,
            window_anims,
            ..
        } = self;
        let Some(s) = window_anims.list[i].still.as_mut() else {
            return;
        };
        if top {
            scene.raise_to_top(s.tree);
        }
        if opening && let Some(wtree) = wtree {
            scene.place_above(s.tree, wtree);
        }
        let (r, opacity) = match button {
            Some(b) => toward(s.rect, b, k),
            None => place(s.rect, scale, true, k),
        };
        scene.buffer_set_dest_size(s.buffer, Some((r.width, r.height).into()));
        scene.set_opacity(s.tree, opacity);
        scene.set_position(s.tree, r.x, r.y);
        scene.set_enabled(s.tree, true);
        let pane = s.pane.as_ref().map(|p| scale_pane(p, s.rect, r));
        s.glass.set(scene, glass, s.backdrop_tree, pane);
    }

    fn complete_window_anim(&mut self, i: usize) {
        let a = self.window_anims.list.remove(i);
        self.redraw_changed(|state| {
            if a.opening
                && let Some(tree) = state.win(a.window).map(|x| x.tree)
            {
                state.scene.set_opacity(tree, 1.0);
            }
            if let Some(s) = a.still {
                state.scene.destroy(s.tree);
            }
        });
    }

    fn on_some_output(&self, rect: Rect) -> bool {
        self.scene.outputs().iter().any(|o| self.touches(o, rect))
    }

    fn touches(&self, output: &Output, rect: Rect) -> bool {
        !self.layout_box(Some(output)).intersect(&rect).is_empty()
    }

    fn schedule_rect(&mut self, rect: Rect) {
        let outputs: Vec<Output> = self
            .scene
            .outputs()
            .iter()
            .filter(|o| self.touches(o, rect))
            .cloned()
            .collect();
        for o in &outputs {
            crate::backend::schedule(self, o);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_opening_grows_from_the_scale_about_the_centre_and_fades_in() {
        let r = Rect::new(100, 50, 400, 200);
        assert_eq!(
            place(r, 0.9, true, 0.0),
            (Rect::new(120, 60, 360, 180), 0.0)
        );
        assert_eq!(place(r, 0.9, true, 1.0), (r, 1.0));
        let (m, o) = place(r, 0.9, true, 0.5);
        assert_eq!(m, Rect::new(110, 55, 380, 190));
        assert_eq!(o, 0.5);
    }

    #[test]
    fn a_closing_shrinks_toward_the_scale_and_fades_out() {
        let r = Rect::new(0, 0, 200, 100);
        assert_eq!(place(r, 0.8, false, 0.0), (r, 1.0));
        assert_eq!(place(r, 0.8, false, 1.0), (Rect::new(20, 10, 160, 80), 0.0));
    }

    #[test]
    fn a_pane_past_its_picture_is_cut_square_on_the_cut_side() {
        let shape = |rect| PaneShape {
            rect,
            corner: &[3, 1],
            square_bottom: false,
            square_top: false,
            square_left: false,
            square_right: false,
        };
        let pane = Pane {
            shapes: vec![
                shape(Rect::new(-790, 10, 1000, 700)),
                shape(Rect::new(-900, 0, 50, 50)),
            ],
            holes: vec![Rect::new(-780, 40, 980, 660), Rect::new(-890, 5, 10, 10)],
        };
        let cut = clip_pane(pane, Rect::new(0, 0, 230, 740));
        let [s] = &cut.shapes[..] else {
            panic!("only the shape inside the picture stays: {:?}", cut.shapes);
        };
        assert_eq!(s.rect, Rect::new(0, 10, 210, 700));
        assert!(s.square_left, "the cut left side is square");
        assert!(!s.square_top && !s.square_right && !s.square_bottom);
        assert_eq!(cut.holes, vec![Rect::new(0, 40, 200, 660)]);
    }

    #[test]
    fn under_reduce_motion_a_window_opens_and_closes_without_animating() {
        for reduce in [false, true] {
            let config = crate::config::Config::parse(&format!(
                "[appearance]\ninterface = \"glass\"\n[effects]\nreduce_motion = {reduce}\n"
            ))
            .unwrap();
            let mut h = crate::harness::Harness::with_config(config);
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let w = h.map_toplevel(&mut c, "one", 300, 200).id;
            assert_eq!(
                h.state.window_anims.list.is_empty(),
                reduce,
                "reduce_motion = {reduce}: an opening runs only without it"
            );
            h.state.finish_window_anims();
            h.state.window_closing(w);
            assert!(
                !reduce || h.state.window_anims.list.is_empty(),
                "no closing either"
            );
        }
    }

    #[test]
    fn an_opening_that_cannot_take_its_still_asks_a_frame_where_the_window_shows() {
        let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        let first = h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        let mut c = h.connect();
        let w = h.map_toplevel(&mut c, "one", 300, 200).id;
        let tree = h.state.win(w).unwrap().tree;
        assert!(
            h.state.outputs_of_nodes(&[tree.into()]).is_empty(),
            "the opening hides the window"
        );
        crate::backend::take_asks();
        h.state.window_anims_frame(&first);
        assert!(
            h.state.window_anims.list.is_empty(),
            "the harness renders no still, so the window just shows"
        );
        assert_eq!(crate::backend::take_scene_outputs(), ["TEST-1"]);
    }

    #[test]
    fn a_minimize_shrinks_into_the_task_button_and_fades_slower_than_it_shrinks() {
        let r = Rect::new(100, 100, 400, 300);
        let button = Rect::new(10, 740, 160, 30);
        assert_eq!(
            toward(r, button, 1.0),
            (r, 1.0),
            "whole: the window as it was"
        );
        assert_eq!(
            toward(r, button, 0.0),
            (Rect::new(70, 740, 40, 30), 0.0),
            "gone: centred on the button and as tall as it"
        );
        let (half, opacity) = toward(r, button, 0.5);
        assert_eq!(half, Rect::new(85, 420, 220, 165));
        assert!(opacity > 0.5, "half shrunk, more than half seen");
        assert_eq!(
            toward(r, Rect::new(512, 768, 0, 0), 0.0).0,
            Rect::new(512, 768, 1, 1),
            "to a point at the screen's foot, never 0x0"
        );
    }

    fn minimize_config(fx: &str) -> crate::config::Config {
        crate::config::Config::parse(&format!(
            "[appearance]\ninterface = \"glass\"\n[effects]\n{fx}\n"
        ))
        .unwrap()
    }

    #[test]
    fn a_restore_grows_from_the_task_button_and_then_asks_no_more_frames() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        let out = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_toplevel(&mut c, "one", 300, 200).id;
        h.state.finish_window_anims();
        h.state.set_minimized(w, true);
        assert!(
            h.state.window_anims.list.is_empty(),
            "the harness renders no still, so the minimize hides the window at once"
        );
        h.state.set_minimized(w, false);
        let button = h.state.task_button_rect(w).expect("its task button");
        let a = &h.state.window_anims.list[..];
        assert!(
            matches!(a, [a] if a.window == w && a.opening && a.button == Some(button)),
            "a restore from its button runs"
        );
        let tree = h.state.win(w).unwrap().tree;
        assert_eq!(
            h.state.scene.opacity(tree),
            Some(0.0),
            "the still shows, not the window"
        );
        h.state.window_anims_frame(&out);
        assert!(
            h.state.window_anims.list.is_empty(),
            "no still: it just shows"
        );
        assert_eq!(h.state.scene.opacity(tree), Some(1.0));
        crate::backend::take_asks();
        h.state.window_anims_frame(&out);
        assert_eq!(
            crate::backend::take_asks(),
            [],
            "a frame after it asks none"
        );
    }

    #[test]
    fn without_the_minimize_animation_or_under_reduce_motion_a_restore_shows_at_once() {
        for fx in ["minimize_animation = false", "reduce_motion = true"] {
            let mut h = crate::harness::Harness::with_config(minimize_config(fx));
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let w = h.map_toplevel(&mut c, "one", 300, 200).id;
            h.state.finish_window_anims();
            h.state.set_minimized(w, true);
            h.state.set_minimized(w, false);
            assert!(
                h.state.window_anims.list.is_empty(),
                "{fx}: no restore runs"
            );
            let tree = h.state.win(w).unwrap().tree;
            assert_eq!(h.state.scene.opacity(tree), Some(1.0), "{fx}");
        }
    }

    #[test]
    fn with_its_own_bar_hidden_a_window_minimizes_to_the_foot_of_its_screen() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        h.output("TEST-1", 1024, 768);
        let second = h.add_output("TEST-2", 800, 600, Some((1024, 0)));
        let mut c = h.connect();
        let w = h.map_toplevel(&mut c, "one", 300, 200).id;
        h.state.finish_window_anims();
        let win = h.state.win_mut(w).unwrap();
        (win.x, win.y) = (1200, 100);
        let on_second = h.state.task_button_rect(w).expect("its button");
        assert!(on_second.x >= 1024, "on the second screen's bar");
        let tree = (h.state.bars.iter())
            .find(|b| b.output == second)
            .map(|b| b.tree)
            .unwrap();
        h.state.scene.set_enabled(tree, false);
        assert_eq!(
            h.state.task_button_rect(w),
            None,
            "never the first screen's bar"
        );
        assert_eq!(
            h.state.minimize_target(w),
            Rect::new(1424, 600, 0, 0),
            "the bottom centre of the second screen"
        );
    }

    #[test]
    fn a_window_whose_button_waits_behind_the_overflow_minimizes_into_it() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        h.output("TEST-1", 640, 480);
        let mut c = h.connect();
        for i in 0..12 {
            h.map_toplevel(&mut c, &format!("app{i}"), 200, 100);
        }
        h.state.finish_window_anims();
        let bar = &h.state.bars[0];
        let more = bar.layout.more.expect("twelve buttons overrun 640 px");
        let hidden = bar.slots[bar.layout.tasks.len() + 1].windows[0];
        let at = h.state.bar_drawn(&bar.output).shown;
        assert_eq!(
            h.state.task_button_rect(hidden),
            Some(Rect::new(
                at.x + more.x,
                at.y + more.y,
                more.width,
                more.height
            ))
        );
    }

    /// Lays a minimize of `w` under way, `ms` in, as `window_leaving` does with a still.
    fn minimizing(h: &mut crate::harness::Harness, w: WindowId, ms: u64) {
        let started = Instant::now() - std::time::Duration::from_millis(ms);
        h.state.window_anims.list.push(Anim {
            window: w,
            still: None,
            opening: false,
            started,
            ms: MINIMIZE_MS,
            scale: 1.0,
            frame: h.state.win(w).unwrap().frame_rect(),
            top: false,
            from: 1.0,
            button: Some(Rect::new(0, 740, 160, 28)),
            waited: 0,
        });
    }

    #[test]
    fn a_restore_during_a_minimize_turns_back_from_where_it_was_in_the_time_left() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_toplevel(&mut c, "one", 300, 200).id;
        h.state.finish_window_anims();
        h.state.set_minimized(w, true);
        minimizing(&mut h, w, 100);
        h.state.set_minimized(w, false);
        let a = &h.state.window_anims.list[..];
        let [a] = a else {
            panic!("one animation, turned back");
        };
        assert!(a.opening && a.window == w);
        assert!(a.from > 0.0 && a.from < 1.0, "from where it stood");
        assert!(a.ms < MINIMIZE_MS, "in the time left");
        assert_eq!(a.at(0.0), a.from, "no jump");
    }

    /// A fullscreen window on a 1024x768 screen, focused, with its animations done.
    fn fullscreen_window() -> (
        crate::harness::Harness,
        Output,
        WindowId,
        crate::harness::TestClient,
    ) {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        let out = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_toplevel(&mut c, "one", 300, 200).id;
        h.state.set_fullscreen(w, true);
        h.roundtrip(&mut c);
        h.state.finish_window_anims();
        assert_eq!(
            h.state.win(w).unwrap().frame_rect(),
            Rect::new(0, 0, 1024, 768)
        );
        (h, out, w, c)
    }

    /// Moves the one animation running `ms` on and runs a frame.
    fn run_on(h: &mut crate::harness::Harness, out: &Output, ms: u64) {
        h.state.window_anims.list[0].started -= std::time::Duration::from_millis(ms);
        h.state.window_anims_frame(out);
    }

    #[test]
    fn a_fullscreen_window_restored_from_its_button_grows_out_of_it_and_ends_fullscreen() {
        let (mut h, out, w, _c) = fullscreen_window();
        h.state.set_minimized(w, true);
        h.state.window_anims.blank_stills = true;
        h.state.set_minimized(w, false);
        let tree = h.state.win(w).unwrap().tree;
        assert_eq!(h.state.scene.parent(tree), Some(h.state.layers.fullscreen));
        run_on(&mut h, &out, u64::from(MINIMIZE_MS) / 2);
        let [a] = &h.state.window_anims.list[..] else {
            panic!("the restore runs on in the fullscreen layer");
        };
        let s = a.still.as_ref().unwrap();
        assert_eq!(
            h.state.scene.parent(s.tree),
            Some(h.state.layers.fullscreen)
        );
        let at = h.state.scene.position(s.tree).unwrap();
        let button = a.button.unwrap();
        assert!(
            at.y > s.rect.y && at.y < button.y,
            "half way, between the screen's top ({}) and the button ({}): {}",
            s.rect.y,
            button.y,
            at.y
        );
        assert_eq!(h.state.scene.opacity(tree), Some(0.0), "the still shows");
        run_on(&mut h, &out, u64::from(MINIMIZE_MS));
        assert!(h.state.window_anims.list.is_empty());
        let win = h.state.win(w).unwrap();
        assert!(win.fullscreen && !win.minimized);
        assert_eq!(win.frame_rect(), Rect::new(0, 0, 1024, 768));
        assert_eq!(h.state.scene.opacity(tree), Some(1.0));
        assert!(h.state.scene.enabled(tree));
        assert_eq!(h.state.scene.parent(tree), Some(h.state.layers.fullscreen));
    }

    #[test]
    fn a_fullscreen_window_restored_behind_the_focus_mid_minimize_turns_back_under_the_bar() {
        let (mut h, out, w, _c) = fullscreen_window();
        h.state.window_anims.blank_stills = true;
        h.state.set_minimized(w, true);
        run_on(&mut h, &out, 100);
        h.state.restore_unfocused(w);
        let tree = h.state.win(w).unwrap().tree;
        assert_eq!(h.state.scene.parent(tree), Some(h.state.layers.windows));
        h.state.window_anims_frame(&out);
        let [a] = &h.state.window_anims.list[..] else {
            panic!("the turn back runs on");
        };
        assert!(a.opening);
        let s = a.still.as_ref().unwrap();
        assert_eq!(h.state.scene.parent(s.tree), Some(h.state.layers.windows));
    }

    #[test]
    fn a_window_restored_with_focus_from_another_desktop_shows_at_once_as_the_desktop_switches() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_toplevel(&mut c, "one", 300, 200).id;
        h.state.set_desktop_count(2);
        h.state.move_to_desktop(&[w], 1);
        h.state.finish_window_anims();
        h.state.set_minimized(w, true);
        h.state.window_anims.blank_stills = true;
        h.state.set_minimized(w, false);
        assert_eq!(h.state.desktops.current, 1, "its desktop shows");
        assert_eq!(h.state.window_anims_running(), 0, "no restore still");
        let tree = h.state.win(w).unwrap().tree;
        assert_eq!(h.state.scene.opacity(tree), Some(1.0));
        assert!(h.state.scene.enabled(tree));
    }

    #[test]
    fn a_huge_windows_minimize_picture_covers_only_its_output() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        let out = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_toplevel(&mut c, "huge", 16000, 16000).id;
        h.state.finish_window_anims();
        h.state.window_anims.blank_stills = true;
        h.state.set_minimized(w, true);
        h.state.window_anims_frame(&out);
        let [a] = &h.state.window_anims.list[..] else {
            panic!("the minimize runs");
        };
        let room = crate::windowstill::still_rect(Rect::new(0, 0, 1024, 768));
        let rect = a.still.as_ref().expect("its picture").rect;
        assert!(
            room.intersect(&rect) == rect,
            "inside the output with room for a shadow, {room:?}: {rect:?}"
        );
    }

    #[test]
    fn a_window_closing_or_unmapped_mid_minimize_drops_its_picture() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        let out = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let w = h.map_toplevel(&mut c, "one", 300, 200).id;
        h.state.finish_window_anims();
        h.state.set_minimized(w, true);
        minimizing(&mut h, w, 50);
        h.state.window_closing(w);
        assert!(h.state.window_anims.list.is_empty(), "closing");
        minimizing(&mut h, w, 50);
        let win = h.state.win_mut(w).unwrap();
        win.mapped = false;
        // Off the output, an uncut minimize would wait out its time.
        win.x = -5000;
        h.state.window_anims_frame(&out);
        assert!(h.state.window_anims.list.is_empty(), "unmapped");
    }

    #[test]
    fn a_window_minimized_while_a_closed_ones_picture_fades_shrinks_over_the_next_one_up() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        let out = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let next = h.map_toplevel(&mut c, "next", 300, 200).id;
        let w = h.map_toplevel(&mut c, "paint", 300, 200).id;
        let gone = h.map_toplevel(&mut c, "charmap", 200, 100);
        h.state.finish_window_anims();
        h.state.window_anims.blank_stills = true;
        c.destroy(gone);
        h.roundtrip(&mut c);
        assert_eq!(h.state.window_anims_running(), 1, "the closed window fades");
        assert_eq!(h.state.focused, Some(w));
        h.state.set_minimized(w, true);
        assert_eq!(h.state.focused, Some(next));
        h.state.window_anims_frame(&out);
        let a = (h.state.window_anims.list.iter())
            .find(|a| a.window == w)
            .expect("the minimize runs");
        let still = a.still.as_ref().expect("its picture").tree.node();
        let next = h.state.win(next).unwrap().tree.node();
        let layer = h.state.scene.parent(h.state.win(w).unwrap().tree).unwrap();
        let stack = h.state.scene.children(layer);
        let at = |n| stack.iter().position(|&x| x == n);
        assert!(
            at(still) > at(next),
            "the picture stays over the window focused next"
        );
    }

    #[test]
    fn show_desktop_keeps_the_shrinking_pictures_in_the_windows_stacking_order() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        let out = h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let a = h.map_toplevel(&mut c, "a", 300, 200).id;
        h.map_toplevel(&mut c, "b", 300, 200);
        let below = h.map_toplevel(&mut c, "c", 300, 200).id;
        h.state.focus_window(a);
        h.state.finish_window_anims();
        h.state.window_anims.blank_stills = true;
        h.state.toggle_show_desktop();
        h.state.window_anims_frame(&out);
        let still = |h: &crate::harness::Harness, w| {
            let a = h.state.window_anims.list.iter().find(|a| a.window == w);
            a.and_then(|a| a.still.as_ref())
                .expect("its picture")
                .tree
                .node()
        };
        let layer = h.state.scene.parent(h.state.win(a).unwrap().tree).unwrap();
        let stack = h.state.scene.children(layer);
        let at = |n| stack.iter().position(|&x| x == n);
        assert!(
            at(still(&h, a)) > at(still(&h, below)),
            "the top window's picture stays over the one under it"
        );
    }

    #[test]
    fn a_window_with_a_dialog_shown_restores_at_once_with_it() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let parent = h.map_toplevel(&mut c, "one", 400, 300);
        h.map_modal(&mut c, "box", parent, (200, 100));
        h.state.finish_window_anims();
        h.state.set_minimized(parent.id, true);
        h.state.set_minimized(parent.id, false);
        assert!(h.state.window_anims.list.is_empty());
        let tree = h.state.win(parent.id).unwrap().tree;
        assert_eq!(h.state.scene.opacity(tree), Some(1.0));
    }

    #[test]
    fn show_desktop_animates_only_the_topmost_windows_each_way() {
        let mut h = crate::harness::Harness::with_config(minimize_config(""));
        h.output("TEST-1", 1920, 1080);
        let mut c = h.connect();
        let ids: Vec<WindowId> = (0..12)
            .map(|i| h.map_toplevel(&mut c, &format!("app{i}"), 300, 200).id)
            .collect();
        h.state.finish_window_anims();
        h.state.toggle_show_desktop();
        let asked = &h.state.window_anims.minimize_stills;
        assert_eq!(asked.len(), BULK_ANIMS);
        let top = &ids[ids.len() - BULK_ANIMS..];
        assert!(
            asked.iter().all(|w| top.contains(w)),
            "the last mapped, on top"
        );
        h.state.toggle_show_desktop();
        let restored = &h.state.window_anims.list;
        assert_eq!(restored.len(), BULK_ANIMS, "restores");
        assert!(restored.iter().all(|a| top.contains(&a.window)));
        assert!(ids.iter().all(|&w| !h.state.win(w).unwrap().minimized));
    }

    fn peek_config(peek: bool) -> crate::config::Config {
        crate::config::Config::parse(&format!(
            "[appearance]\ninterface = \"glass\"\n[switcher]\npeek = {peek}\n[taskbar]\npeek = {peek}\n"
        ))
        .unwrap()
    }

    #[test]
    fn show_desktop_during_the_strips_peek_minimizes_the_hidden_windows_at_once() {
        for peek in [false, true] {
            let mut h = crate::harness::Harness::with_config(peek_config(peek));
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let a = h.map_toplevel(&mut c, "one", 300, 200).id;
            let b = h.map_toplevel(&mut c, "two", 300, 200).id;
            h.state.finish_window_anims();
            let bar = &h.state.bars[0];
            let strip = bar.layout.show_desktop.expect("the strip");
            let at = h.state.bar_drawn(&bar.output).shown;
            let (x, y) = (
                at.x + strip.x + strip.width / 2,
                at.y + strip.y + strip.height / 2,
            );
            h.pointer_to(f64::from(x), f64::from(y));
            h.run_for(600);
            assert_eq!(h.state.peek.active(), peek);
            h.button(crate::input::BTN_LEFT, true);
            h.button(crate::input::BTN_LEFT, false);
            let asked = &h.state.window_anims.minimize_stills;
            match peek {
                true => assert!(asked.is_empty(), "already out of sight"),
                false => assert_eq!(asked.len(), 2, "{a:?} {b:?} animate"),
            }
            assert!(h.state.win(a).unwrap().minimized && h.state.win(b).unwrap().minimized);
        }
    }

    #[test]
    fn picking_a_peeked_minimized_window_in_alt_tab_shows_it_where_it_stands() {
        for peek in [false, true] {
            let mut h = crate::harness::Harness::with_config(peek_config(peek));
            h.output("TEST-1", 1024, 768);
            let mut c = h.connect();
            let low = h.map_toplevel(&mut c, "low", 300, 200).id;
            h.map_toplevel(&mut c, "top", 300, 200);
            h.state.set_minimized(low, true);
            h.state.finish_window_anims();
            h.state.open_switcher(crate::keys::MOD_ALT);
            h.run_for(600);
            assert_eq!(h.state.peek.active(), peek);
            h.state.switcher_commit();
            assert!(!h.state.win(low).unwrap().minimized);
            assert_eq!(
                h.state.window_anims.list.len(),
                usize::from(!peek),
                "peek {peek}: the restore animates only from the button"
            );
        }
    }

    #[test]
    fn ease_runs_from_0_to_1_ahead_of_linear() {
        assert_eq!(ease(0.0), 0.0);
        assert_eq!(ease(1.0), 1.0);
        assert_eq!(ease(-1.0), 0.0);
        assert_eq!(ease(2.0), 1.0);
        assert!(ease(0.5) > 0.5, "ahead of linear halfway");
        assert!(ease(0.9) < 1.0);
    }

    #[test]
    fn the_glass_under_a_still_stretches_with_it() {
        let pane = Pane {
            shapes: vec![PaneShape {
                rect: Rect::new(10, 10, 200, 100),
                corner: &[3, 1, 1],
                square_bottom: false,
                square_top: false,
                square_left: false,
                square_right: false,
            }],
            holes: vec![Rect::new(14, 40, 192, 66)],
        };
        let from = Rect::new(0, 0, 220, 120);
        let half = scale_pane(&pane, from, Rect::new(55, 30, 110, 60));
        assert_eq!(half.shapes[0].rect, Rect::new(5, 5, 100, 50));
        assert_eq!(
            half.shapes[0].corner,
            &[3, 1, 1],
            "the corners keep their cut"
        );
        assert_eq!(half.holes[0], Rect::new(7, 20, 96, 33));
        assert_eq!(scale_pane(&pane, from, from), pane, "whole size: unchanged");
    }
}
