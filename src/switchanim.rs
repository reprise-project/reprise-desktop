use std::time::{Duration, Instant};

use reprisekit::anim::{Ease, Tween};
use reprisescene::{BufferId, Input, TreeId};
use smithay::backend::renderer::Texture;
use smithay::output::Output;
use smithay::reexports::calloop::{Idle, RegistrationToken};
use smithay::utils::Rectangle;

use crate::compositor::State;
use crate::config::SwitchStyle;
use crate::raster::Rect;
use crate::window::WindowId;

const ZOOM_TO: f64 = 0.9;

/// The longest a slide holds the old desktop on screen for the new one's background to load.
const PICTURE_WAIT: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// Layout coordinates.
    pub dest: Rect,
    /// Logical px from the still's origin.
    pub src: Rect,
    pub opacity: f32,
}

fn clipped(moved: Rect, area: Rect, still: Rect, opacity: f32) -> Option<Piece> {
    let dest = moved.intersect(&area);
    if dest.is_empty() {
        return None;
    }
    let src = Rect::new(
        dest.x - moved.x + area.x - still.x,
        dest.y - moved.y + area.y - still.y,
        dest.width,
        dest.height,
    );
    Some(Piece { dest, src, opacity })
}

/// The old and the new desktop's x offsets at eased progress `e`.
pub fn slide_shift(width: i32, forward: bool, e: f64) -> (i32, i32) {
    let sign = if forward { -1 } else { 1 };
    let old = sign * (e.clamp(0.0, 1.0) * f64::from(width)).round() as i32;
    (old, old - sign * width)
}

/// Where the old and the new desktop's stills go at eased progress `e`.
pub fn pieces(
    style: SwitchStyle,
    still: Rect,
    area: Rect,
    forward: bool,
    e: f64,
) -> (Option<Piece>, Option<Piece>) {
    let e = e.clamp(0.0, 1.0);
    let whole = Rect::new(area.x - still.x, area.y - still.y, area.width, area.height);
    let sign = if forward { -1 } else { 1 };
    let fading = (1.0 - e) as f32;
    match style {
        SwitchStyle::None => (None, None),
        SwitchStyle::Slide => {
            let (old, new) = slide_shift(area.width, forward, e);
            let old = Rect::new(area.x + old, area.y, area.width, area.height);
            let new = Rect::new(area.x + new, area.y, area.width, area.height);
            (clipped(old, area, still, 1.0), clipped(new, area, still, 1.0))
        }
        SwitchStyle::SlideVertical => {
            let shift = sign * (e * area.height as f64).round() as i32;
            let old = Rect::new(area.x, area.y + shift, area.width, area.height);
            let new = Rect::new(area.x, old.y - sign * area.height, area.width, area.height);
            (clipped(old, area, still, 1.0), clipped(new, area, still, 1.0))
        }
        SwitchStyle::Fade => (Some(Piece { dest: area, src: whole, opacity: fading }), None),
        SwitchStyle::Zoom => {
            let s = 1.0 - (1.0 - ZOOM_TO) * e;
            let w = (area.width as f64 * s).round() as i32;
            let h = (area.height as f64 * s).round() as i32;
            let dest =
                Rect::new(area.x + (area.width - w) / 2, area.y + (area.height - h) / 2, w, h);
            let old = (!dest.is_empty()).then_some(Piece { dest, src: whole, opacity: fading });
            (old, None)
        }
        SwitchStyle::Wipe => {
            let cut = (e * area.width as f64).round() as i32;
            let left = if forward { 0 } else { cut };
            let dest = Rect::new(area.x + left, area.y, area.width - cut, area.height);
            let old = (!dest.is_empty()).then_some(Piece {
                dest,
                src: Rect::new(whole.x + left, whole.y, dest.width, dest.height),
                opacity: 1.0,
            });
            (old, None)
        }
    }
}

fn needs_new_still(style: SwitchStyle) -> bool {
    matches!(style, SwitchStyle::Slide | SwitchStyle::SlideVertical)
}

struct Screen {
    output: Output,
    still: Rect,
    area: Rect,
    fullscreen: bool,
    old: Still,
    new: Option<Still>,
}

struct Still {
    node: BufferId,
    px: (i32, i32),
}

pub struct SwitchAnim {
    tree: Option<TreeId>,
    idle: Option<Idle<'static>>,
    /// Ends [`PICTURE_WAIT`]; None unless a slide waits.
    wait: Option<RegistrationToken>,
    screens: Vec<Screen>,
    style: SwitchStyle,
    ms: u32,
    from: usize,
    forward: bool,
    /// How far the switch has gone, once it runs.
    run: Option<Tween>,
    drag: Option<(usize, f64)>,
}

impl Default for SwitchAnim {
    fn default() -> Self {
        SwitchAnim {
            tree: None,
            idle: None,
            wait: None,
            screens: Vec::new(),
            style: SwitchStyle::None,
            ms: 0,
            from: 0,
            forward: true,
            run: None,
            drag: None,
        }
    }
}

/// For the overview's grids to slide along; `only` limits it to one screen.
fn overview_shifts(a: &SwitchAnim, only: Option<&Output>, e: f64) -> Vec<(Output, (i32, i32))> {
    if a.style != SwitchStyle::Slide {
        return Vec::new();
    }
    (a.screens.iter())
        .filter(|s| only.is_none_or(|o| *o == s.output))
        .map(|s| (s.output.clone(), slide_shift(s.area.width, a.forward, e)))
        .collect()
}

pub fn drag_finish(p: f64, commit: bool) -> ((f64, f64), f64) {
    let p = p.clamp(0.0, 1.0);
    let to = if commit { 1.0 } else { 0.0 };
    ((p, to), (to - p).abs().max(0.2))
}

impl State {
    pub fn cancel_switch_anim(&mut self) {
        let a = &mut self.switch_anim;
        if let Some(idle) = a.idle.take() {
            idle.cancel();
        }
        if let Some(wait) = a.wait.take() {
            self.handle.remove(wait);
        }
        a.run = None;
        a.drag = None;
        let screens = std::mem::take(&mut a.screens);
        if let Some(tree) = a.tree.take() {
            self.scene.destroy(tree);
        }
        for s in &screens {
            crate::backend::schedule(self, &s.output);
        }
        self.overview_slide_end();
    }

    /// Called before `desktops.current` changes.
    pub fn switch_leaving(&mut self) {
        self.finish_window_anims();
        self.cancel_switch_anim();
        let cfg = self.config.workspace_animation;
        if !cfg.enabled() || self.desktop_locked() {
            return;
        }
        let tree = self.scene.tree_create(self.layers.switching);
        let mut screens = Vec::new();
        for output in self.scene.outputs().to_vec() {
            let b = self.layout_box(Some(&output));
            if b.is_empty() {
                continue;
            }
            let Some(old) = self.still_of(&output, b, tree) else {
                continue;
            };
            let whole = Piece { dest: b, src: Rect::new(0, 0, b.width, b.height), opacity: 1.0 };
            self.place_still(&old, b, Some(whole));
            screens.push(Screen {
                fullscreen: self.fullscreen_on(b),
                output,
                still: b,
                area: b,
                old,
                new: None,
            });
        }
        if screens.is_empty() {
            self.scene.destroy(tree);
            return;
        }
        let idle = self.handle.insert_idle(|state| state.switch_settled());
        let a = &mut self.switch_anim;
        a.tree = Some(tree);
        a.idle = Some(idle);
        a.screens = screens;
        a.style = cfg.style;
        a.ms = cfg.ms;
        a.from = self.desktops.current;
    }

    pub fn desktop_drag(&mut self, p: f64) {
        use crate::desktops::Step;
        if self.desktop_locked() {
            return;
        }
        let step = if p < 0.0 { Step::Prev } else { Step::Next };
        let target = self.desktops.step(step);
        if self.switch_anim.drag.is_none() {
            let Some(to) = target else {
                return;
            };
            if !self.drag_begin(to) {
                return;
            }
        }
        let e = match target {
            Some(to) => {
                if self.switch_anim.drag.is_some_and(|(n, _)| n != to) && !self.drag_retarget(to) {
                    return;
                }
                p.abs().min(1.0)
            }
            None => 0.0,
        };
        if let Some((to, _)) = self.switch_anim.drag {
            self.overview_slide_target(to);
        }
        let a = &mut self.switch_anim;
        if let Some(d) = a.drag.as_mut() {
            d.1 = e;
        }
        a.forward = p >= 0.0;
        self.drag_place(e);
    }

    pub fn desktop_drag_end(&mut self, commit: bool) -> bool {
        let Some((to, e)) = self.switch_anim.drag.take() else {
            return false;
        };
        let commit = commit && e > 0.0;
        if commit {
            self.overview_slide_commit();
            self.switch_desktop_as(to, false);
        }
        let ((from, to), share) = drag_finish(e, commit);
        let a = &mut self.switch_anim;
        let ms = ((f64::from(a.ms) * share).round() as u32).max(1);
        a.run = Some(Tween::new(from, to, Instant::now(), ms, Ease::OutCubic));
        self.schedule_switch();
        true
    }

    fn schedule_switch(&mut self) {
        let outputs: Vec<Output> =
            self.switch_anim.screens.iter().map(|s| s.output.clone()).collect();
        for o in &outputs {
            crate::backend::schedule(self, o);
        }
    }

    /// The whole box under a fullscreen window (`full` when one was there), else the part that
    /// windows use.
    fn slide_area(&self, output: &Output, b: Rect, full: bool) -> Rect {
        if full || self.fullscreen_on(b) { b } else { self.usable_area(Some(output)).intersect(&b) }
    }

    /// For a lock, a reader's click or a key on a bar item: its desktop slide comes down and the
    /// overview it fades is back as the swipe found it.
    pub fn drop_kept_swipe(&mut self) {
        let fade = self.pointers.swipe.take().and_then(|k| k.fading_overview());
        if self.switch_anim.drag.is_some() {
            self.cancel_switch_anim();
        }
        match fade {
            Some(true) => self.set_overview_fade(1.0),
            Some(false) => self.close_overview(),
            None => {}
        }
    }

    /// Before a key acts on the overview: it stays, fully shown, so the fingers moving on or
    /// lifting leave it be.
    pub fn settle_kept_swipe_shown(&mut self) {
        if self.pointers.swipe.take().is_none() {
            return;
        }
        if self.switch_anim.drag.is_some() {
            self.cancel_switch_anim();
        }
        self.set_overview_fade(1.0);
    }

    fn drag_begin(&mut self, to: usize) -> bool {
        self.finish_window_anims();
        self.cancel_switch_anim();
        let tree = self.scene.tree_create(self.layers.switching);
        let mut screens = Vec::new();
        for output in self.scene.outputs().to_vec() {
            let b = self.layout_box(Some(&output));
            if b.is_empty() {
                continue;
            }
            let Some(old) = self.still_of(&output, b, tree) else {
                continue;
            };
            let area = self.slide_area(&output, b, false);
            if area.is_empty() {
                self.scene.destroy(old.node);
                continue;
            }
            screens.push(Screen {
                fullscreen: self.fullscreen_on(b),
                output,
                still: b,
                area,
                old,
                new: None,
            });
        }
        let a = &mut self.switch_anim;
        a.tree = Some(tree);
        a.screens = screens;
        a.style = SwitchStyle::Slide;
        a.ms = self.config.workspace_animation.ms;
        a.from = self.desktops.current;
        a.drag = Some((to, 0.0));
        if !self.drag_retarget(to) {
            self.cancel_switch_anim();
            return false;
        }
        true
    }

    /// Swaps in desktop `to`'s stills. False, the slide given up, when an output cannot render one.
    fn drag_retarget(&mut self, to: usize) -> bool {
        let Some(tree) = self.switch_anim.tree else {
            return false;
        };
        let mut screens = std::mem::take(&mut self.switch_anim.screens);
        for s in &mut screens {
            if let Some(n) = s.new.take() {
                self.scene.destroy(n.node);
            }
        }
        let shown = self.show_only_desktop(to);
        let mut ok = !screens.is_empty();
        for s in &mut screens {
            s.new = self.still_of(&s.output, s.still, tree);
            ok &= s.new.is_some();
        }
        for (tree, on) in shown {
            self.scene.set_enabled(tree, on);
        }
        self.switch_anim.screens = screens;
        if let Some(d) = self.switch_anim.drag.as_mut() {
            d.0 = to;
        }
        ok
    }

    fn show_only_desktop(&mut self, n: usize) -> Vec<(TreeId, bool)> {
        let all: Vec<(WindowId, TreeId)> =
            self.windows.iter().filter(|w| w.mapped).map(|w| (w.id, w.tree)).collect();
        let mut was = Vec::with_capacity(all.len());
        for (w, tree) in all {
            was.push((tree, self.scene.enabled(tree)));
            let show = self.desktop_of(w).is_none_or(|d| d == n) && !self.minimized_along_chain(w);
            self.scene.set_enabled(tree, show);
        }
        was
    }

    fn drag_place(&mut self, e: f64) {
        self.place_screens(None, e);
        self.schedule_switch();
    }

    /// Moves the stills, and the overview over them, `e` of the way; `only` limits it to one
    /// screen.
    fn place_screens(&mut self, only: Option<&Output>, e: f64) {
        let shifts = overview_shifts(&self.switch_anim, only, e);
        let (style, forward) = (self.switch_anim.style, self.switch_anim.forward);
        let screens = std::mem::take(&mut self.switch_anim.screens);
        for s in screens.iter().filter(|s| only.is_none_or(|o| *o == s.output)) {
            let (old, new) = pieces(style, s.still, s.area, forward, e);
            self.place_still(&s.old, s.still, old);
            if let Some(n) = &s.new {
                self.place_still(n, s.still, new);
            }
        }
        self.switch_anim.screens = screens;
        self.overview_slide_place(&shifts);
    }

    fn switch_settled(&mut self) {
        self.switch_anim.idle = None;
        if needs_new_still(self.switch_anim.style) && self.wallpaper_coming() {
            let wait = crate::timers::once(&self.handle, PICTURE_WAIT, State::switch_start);
            self.switch_anim.wait = Some(wait);
        } else {
            self.switch_start();
        }
    }

    /// Whether a slide has yet to take its picture of the new desktop.
    pub(crate) fn slide_ahead(&self) -> bool {
        let a = &self.switch_anim;
        needs_new_still(a.style) && (a.idle.is_some() || a.wait.is_some())
    }

    /// The new desktop shows its own background: a slide that waited for it starts.
    pub(crate) fn slide_waited(&mut self) {
        if let Some(wait) = self.switch_anim.wait.take() {
            self.handle.remove(wait);
            self.switch_start();
        }
    }

    fn switch_start(&mut self) {
        self.switch_anim.wait = None;
        let a = &self.switch_anim;
        let Some(tree) = a.tree.filter(|_| self.desktops.current != a.from) else {
            self.cancel_switch_anim();
            return;
        };
        let style = a.style;
        let mut screens = std::mem::take(&mut self.switch_anim.screens);
        for s in &mut screens {
            s.area = self.slide_area(&s.output, s.still, s.fullscreen);
            if needs_new_still(style) {
                s.new = self.still_of(&s.output, s.still, tree);
            }
        }
        // A slide with a still missing would show the live desktop at the
        // wrong place; give that output up.
        screens.retain(|s| {
            let keep = !s.area.is_empty() && (s.new.is_some() || !needs_new_still(style));
            if !keep {
                self.scene.destroy(s.old.node);
                if let Some(n) = &s.new {
                    self.scene.destroy(n.node);
                }
            }
            keep
        });
        if screens.is_empty() {
            self.cancel_switch_anim();
            return;
        }
        self.switch_anim.screens = screens;
        self.switch_anim.forward = self.desktops.current > self.switch_anim.from;
        let ms = self.switch_anim.ms;
        self.switch_anim.run = Some(Tween::new(0.0, 1.0, Instant::now(), ms, Ease::OutCubic));
        self.schedule_switch();
    }

    /// Called from the output's render, so the steps follow its own refresh.
    pub fn switch_anim_frame(&mut self, output: &Output) {
        let a = &self.switch_anim;
        let Some(run) = a.run else {
            return;
        };
        let now = Instant::now();
        if run.settled(now) {
            self.cancel_switch_anim();
            return;
        }
        if a.screens.iter().any(|s| s.output == *output) {
            self.place_screens(Some(output), run.value(now));
            // Late in the ease a frame can move nothing and so damage nothing; ask anyway, so the
            // end still comes.
            crate::backend::schedule(self, output);
        }
    }

    fn place_still(&mut self, still: &Still, b: Rect, piece: Option<Piece>) {
        let node = still.node;
        let Some(p) = piece else {
            self.scene.set_enabled(node, false);
            return;
        };
        // From the still's own size, so a rounded fractional scale still lines up.
        let sx = f64::from(still.px.0) / f64::from(b.width.max(1));
        let sy = f64::from(still.px.1) / f64::from(b.height.max(1));
        let src = Rectangle::new(
            (f64::from(p.src.x) * sx, f64::from(p.src.y) * sy).into(),
            (f64::from(p.src.width) * sx, f64::from(p.src.height) * sy).into(),
        );
        self.scene.buffer_set_source_box(node, Some(src));
        self.scene.buffer_set_dest_size(node, Some((p.dest.width, p.dest.height).into()));
        self.scene.set_opacity(node, p.opacity);
        self.scene.set_position(node, p.dest.x, p.dest.y);
        self.scene.set_enabled(node, true);
    }

    /// `output`'s box `b` without anything from `layers.switching` up, on a new, hidden buffer.
    fn still_of(&mut self, output: &Output, b: Rect, tree: TreeId) -> Option<Still> {
        let l = &self.layers;
        let above = [l.switching, l.balloons, l.menu, l.overlay, l.lock];
        let shown: Vec<bool> = above.iter().map(|&t| self.scene.enabled(t)).collect();
        for &t in &above {
            self.scene.set_enabled(t, false);
        }
        let scale = output.current_scale().fractional_scale();
        let texture = self.render_region((b.x, b.y), b.width, b.height, scale);
        for (&t, on) in above.iter().zip(shown) {
            self.scene.set_enabled(t, on);
        }
        let texture = texture?;
        let size = texture.size();
        let State { scene, backend, .. } = self;
        let renderer = &backend.as_ref()?.renderer;
        let node = scene.buffer_create(tree);
        scene.buffer_set_texture(node, renderer, texture);
        scene.set_input(node, Input::Passthrough);
        scene.set_enabled(node, false);
        Some(Still { node, px: (size.w, size.h) })
    }

    /// Counts only a fullscreen window that keeps its screen ([`State::restack`]).
    pub(crate) fn fullscreen_on(&self, b: Rect) -> bool {
        let lifted = self.layers.fullscreen;
        self.windows.iter().any(|w| {
            w.mapped
                && w.fullscreen
                && self.scene.enabled(w.tree)
                && self.scene.parent(w.tree) == Some(lifted)
                && !w.frame_rect().intersect(&b).is_empty()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: Rect = Rect::new(100, 0, 1000, 800);
    const A: Rect = Rect::new(100, 0, 1000, 760);

    fn at(style: SwitchStyle, forward: bool, e: f64) -> (Option<Piece>, Option<Piece>) {
        pieces(style, B, A, forward, e)
    }

    #[test]
    fn a_lock_mid_swipe_drops_the_swipe_and_its_slide() {
        let config = crate::config::Config {
            base: repriseconf::config::Config { workspaces: 4, ..Default::default() },
            ..Default::default()
        };
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        h.swipe_with(3, &[(60.0, 0.0); 3], |h| {
            assert!(h.state.pointers.swipe.is_some(), "the swipe is kept");
            // The harness renders no stills, so a bare tree stands in for the slide.
            let tree = h.state.scene.tree_create(h.state.layers.switching);
            h.state.switch_anim.tree = Some(tree);
            h.state.switch_anim.drag = Some((1, 0.4));
            crate::lockview::lock(&mut h.state);
            assert!(h.state.pointers.swipe.is_none(), "the lock drops the swipe");
            assert_eq!(h.state.switch_anim.drag, None, "and its slide");
            assert_eq!(h.state.switch_anim.tree, None, "with the slide's stills");
        });
        assert_eq!(h.state.desktops.current, 0, "the lift switches nothing");
    }

    #[test]
    fn a_slide_waits_for_the_new_desktops_background_and_finds_it_whole() {
        let config = crate::config::Config::parse(
            "[workspaces]\ncount = 2\nanimation = \"slide\"\n\
             [wallpaper]\nimage = \"reprise:tarn/blue\"\n\
             desktops = [\"\", \"reprise:tarn/dusk\"]\n",
        );
        let mut h = crate::harness::Harness::with_config(config.unwrap());
        let output = h.output("A-1", 320, 200);
        h.state.apply_wallpaper_config();
        h.until("the first background", |s| s.wallpaper_ready(&output));
        h.state.show_desktop(1, false);
        // The harness renders no stills, so a bare tree stands in for the slide.
        h.state.switch_anim.style = SwitchStyle::Slide;
        h.state.switch_anim.tree = Some(h.state.scene.tree_create(h.state.layers.switching));
        h.state.switch_settled();
        // A longer wait, for a machine too busy to draw the background in time.
        let long = Duration::from_secs(60);
        let long = crate::timers::once(&h.state.handle, long, State::switch_start);
        let wait = h.state.switch_anim.wait.replace(long).expect("a wait for the background");
        h.state.handle.remove(wait);
        h.until("the slide", |s| s.switch_anim.wait.is_none());
        assert!(h.state.wallpaper_ready(&output));
        assert!(h.state.wallpaper.as_ref().unwrap().buffers().1.is_empty(), "no fade under it");
    }

    #[test]
    fn a_slide_starts_on_the_old_desktop_and_ends_on_the_new_one() {
        for style in [SwitchStyle::Slide, SwitchStyle::SlideVertical] {
            for forward in [true, false] {
                let (old, new) = at(style, forward, 0.0);
                let old = old.unwrap();
                assert_eq!(old.dest, A, "{style:?}");
                assert_eq!(old.src, Rect::new(0, 0, 1000, 760));
                assert_eq!(new, None, "the new one waits off the area");
                let (old, new) = at(style, forward, 1.0);
                assert_eq!(old, None);
                let new = new.unwrap();
                assert_eq!(new.dest, A);
                assert_eq!(new.src, Rect::new(0, 0, 1000, 760));
            }
        }
    }

    #[test]
    fn a_later_desktop_slides_in_from_the_right() {
        let (old, new) = at(SwitchStyle::Slide, true, 0.25);
        let (old, new) = (old.unwrap(), new.unwrap());
        assert_eq!(old.dest, Rect::new(100, 0, 750, 760));
        assert_eq!(old.src, Rect::new(250, 0, 750, 760));
        assert_eq!(new.dest, Rect::new(850, 0, 250, 760));
        assert_eq!(new.src, Rect::new(0, 0, 250, 760));
        let (old, new) = at(SwitchStyle::Slide, false, 0.25);
        assert_eq!(old.unwrap().dest, Rect::new(350, 0, 750, 760));
        let new = new.unwrap();
        assert_eq!(new.dest, Rect::new(100, 0, 250, 760));
        assert_eq!(new.src, Rect::new(750, 0, 250, 760));
    }

    #[test]
    fn a_later_desktop_slides_up_from_below_and_never_over_the_taskbar() {
        let (old, new) = at(SwitchStyle::SlideVertical, true, 0.5);
        let (old, new) = (old.unwrap(), new.unwrap());
        assert_eq!(old.dest, Rect::new(100, 0, 1000, 380));
        assert_eq!(old.src, Rect::new(0, 380, 1000, 380));
        assert_eq!(new.dest, Rect::new(100, 380, 1000, 380));
        assert_eq!(new.src, Rect::new(0, 0, 1000, 380));
        assert!(new.dest.bottom() <= A.bottom());
    }

    #[test]
    fn the_source_is_offset_into_the_still_by_the_area() {
        let area = Rect::new(100, 40, 1000, 760);
        let (old, _) = pieces(SwitchStyle::Slide, B, area, true, 0.0);
        assert_eq!(old.unwrap().src, Rect::new(0, 40, 1000, 760));
        let (old, _) = pieces(SwitchStyle::Fade, B, area, true, 0.5);
        assert_eq!(old.unwrap().src, Rect::new(0, 40, 1000, 760));
    }

    #[test]
    fn a_fade_thins_the_old_desktop_over_the_live_one() {
        let (old, new) = at(SwitchStyle::Fade, true, 0.25);
        let old = old.unwrap();
        assert_eq!(old.dest, A);
        assert_eq!(old.opacity, 0.75);
        assert_eq!(new, None);
        assert_eq!(at(SwitchStyle::Fade, false, 1.0).0.unwrap().opacity, 0.0);
    }

    #[test]
    fn a_zoom_shrinks_the_old_desktop_about_the_middle() {
        let (old, new) = at(SwitchStyle::Zoom, true, 1.0);
        let old = old.unwrap();
        assert_eq!(old.dest, Rect::new(150, 38, 900, 684));
        assert_eq!(old.src, Rect::new(0, 0, 1000, 760), "the whole still, scaled");
        assert_eq!(old.opacity, 0.0);
        assert_eq!(new, None);
        assert_eq!(at(SwitchStyle::Zoom, true, 0.0).0.unwrap().dest, A);
    }

    #[test]
    fn a_wipe_uncovers_from_the_side_the_desktop_comes_from() {
        let (old, _) = at(SwitchStyle::Wipe, true, 0.25);
        let old = old.unwrap();
        assert_eq!(old.dest, Rect::new(100, 0, 750, 760));
        assert_eq!(old.src, Rect::new(0, 0, 750, 760));
        let (old, _) = at(SwitchStyle::Wipe, false, 0.25);
        let old = old.unwrap();
        assert_eq!(old.dest, Rect::new(350, 0, 750, 760));
        assert_eq!(old.src, Rect::new(250, 0, 750, 760));
        assert_eq!(at(SwitchStyle::Wipe, true, 1.0).0, None);
    }

    #[test]
    fn no_style_shows_nothing_and_only_slides_want_the_new_still() {
        assert_eq!(at(SwitchStyle::None, true, 0.5), (None, None));
        for style in SwitchStyle::ALL {
            let wants = matches!(style, SwitchStyle::Slide | SwitchStyle::SlideVertical);
            assert_eq!(needs_new_still(style), wants, "{style:?}");
            if !wants {
                assert_eq!(at(style, true, 0.5).1, None, "{style:?}");
            }
        }
    }

    #[test]
    fn a_slide_shifts_the_old_desktop_out_and_the_new_one_in_beside_it() {
        assert_eq!(slide_shift(1000, true, 0.0), (0, 1000));
        assert_eq!(slide_shift(1000, true, 0.25), (-250, 750));
        assert_eq!(slide_shift(1000, false, 0.25), (250, -750));
        assert_eq!(slide_shift(1000, true, 1.0), (-1000, 0));
        assert_eq!(slide_shift(1000, false, 1.5), (1000, 0), "clamped to the way");
    }

    #[test]
    fn a_swipe_runs_on_from_where_the_fingers_left_it() {
        assert_eq!(drag_finish(0.4, true), ((0.4, 1.0), 0.6));
        assert_eq!(drag_finish(0.4, false), ((0.4, 0.0), 0.4));
        assert_eq!(drag_finish(0.95, true).1, 0.2);
        assert_eq!(drag_finish(1.3, true), ((1.0, 1.0), 0.2));
    }
}
