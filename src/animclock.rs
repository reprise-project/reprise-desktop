//! Shell animations posed on the frame clock: each running one steps in every frame's `advance`
//! at that frame's time and asks the next frame on the outputs it moves on, until it settles.

use std::time::{Duration, Instant};

use reprisescene::TreeId;
use smithay::output::Output;
use smithay::reexports::calloop::{
    RegistrationToken,
    timer::{TimeoutAction, Timer},
};

use crate::compositor::State;

/// How long the running animations go without a frame before a timer steps them, so one still
/// ends while its outputs render nothing (switched off, away, or showing none of it). The harness
/// draws no frames, so in tests the timer stands in for them at about a frame's pace.
const FALLBACK: Duration = Duration::from_millis(if cfg!(test) { 16 } else { 250 });

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anim {
    /// Caption buttons and Start fading lit or dark (`hoverfade`).
    Hover,
    /// Task buttons sliding and floating in a drag (`taskslide`).
    TaskSlide,
    /// The tray arrow's run of hidden icons sliding out or back (`trayreveal`).
    TrayReveal,
    /// Menus fading or unrolling in (`menuview`).
    MenuOpen,
    /// The Start panel fading or unrolling in, and its pictures crossfading (`startpanelview`).
    StartPanel,
    /// Closed menus, Start panel and tray flyout fading out, and the flyout fading in
    /// (`popupfade`).
    PopupFade,
    /// Notification balloons sliding and Droplet beads in motion (`notifyview`).
    Notify,
    /// The wallpaper fading in over the picture before (`wallpaperview`).
    Wallpaper,
    /// The idle dim darkening the screens (`idle`).
    IdleDim,
    /// The greyed still under a Welcome panel fading in (`dialogview`).
    DialogFade,
    /// Windows fading into and out of a peek's form (`peek`).
    PeekFade,
    /// Tooltips fading in and out (`tooltip`).
    TipFade,
    /// The task button's preview panel fading in, out and between buttons (`taskpreview`).
    PreviewFade,
    /// The Alt+Tab panel fading in and out (`switcherview`).
    SwitcherFade,
    /// The Alt+Tab selection gliding between entries (`switcherview`).
    SwitcherGlide,
}

impl Anim {
    /// Poses `self` at `now` and, while it moves, asks the next frame on the outputs it is on;
    /// whether it still moves.
    fn step(self, state: &mut State, now: Instant) -> bool {
        match self {
            Anim::Hover => state.hover_step(now),
            Anim::TaskSlide => state.slide_step(now),
            Anim::TrayReveal => crate::trayreveal::step(state, now),
            Anim::MenuOpen => state.menu_open_step(now),
            Anim::StartPanel => state.start_panel_step(now),
            Anim::PopupFade => crate::popupfade::step(state, now),
            Anim::Notify => crate::notifyview::motion::step(state, now),
            Anim::Wallpaper => state.wallpaper_fade_step(now),
            Anim::IdleDim => crate::idle::dim_step(state, now),
            Anim::DialogFade => state.dialog_fade_step(now),
            Anim::PeekFade => crate::peek::fade_step(state, now),
            Anim::TipFade => crate::tooltip::fade_step(state, now),
            Anim::PreviewFade => crate::taskpreview::fade_step(state, now),
            Anim::SwitcherFade => state.switcher_fade_step(now),
            Anim::SwitcherGlide => state.switcher_glide_step(now),
        }
    }
}

#[derive(Default)]
pub struct AnimClock {
    running: Vec<Anim>,
    stepped: Option<Instant>,
    fallback: Option<RegistrationToken>,
    /// A step is queued for the loop's next turn.
    kicked: bool,
}

#[cfg(test)]
impl AnimClock {
    pub fn running(&self, a: Anim) -> bool {
        self.running.contains(&a)
    }
}

impl State {
    /// `a` steps on the loop's next turn, which asks its first frame, and then on every frame
    /// until it settles.
    pub fn animate(&mut self, a: Anim) {
        if !self.anim_clock.running.contains(&a) {
            self.anim_clock.running.push(a);
        }
        arm_fallback(self);
        if !self.anim_clock.kicked {
            self.anim_clock.kicked = true;
            self.insert_idle_woken(|state| {
                state.anim_clock.kicked = false;
                step(state, now());
            });
        }
    }
}

/// Steps every running animation at the frame's time: from `backend::advance`.
pub fn frame(state: &mut State) {
    step(state, now());
}

#[cfg(test)]
thread_local! {
    static CLOCK: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) };
}

/// The time an animation starts, turns or steps at; a test may hold it ([`hold_clock`]).
pub fn now() -> Instant {
    #[cfg(test)]
    if let Some(t) = CLOCK.get() {
        return t;
    }
    Instant::now()
}

/// Stops [`now`] on this thread, so a test's animations sit at the times it sets however slow
/// it runs; [`pass`] moves it on.
#[cfg(test)]
pub fn hold_clock() {
    CLOCK.set(Some(Instant::now()));
}

/// Holds [`now`] at `t` on this thread.
#[cfg(test)]
pub fn hold_clock_at(t: Instant) {
    CLOCK.set(Some(t));
}

/// Lets [`now`] run with the wall clock again.
#[cfg(test)]
pub fn release_clock() {
    CLOCK.set(None);
}

/// Moves the held clock on by `ms`.
#[cfg(test)]
pub fn pass(ms: u64) {
    let t = CLOCK.get().expect("the clock is held");
    CLOCK.set(Some(t + Duration::from_millis(ms)));
}

/// Steps every running animation at `now` and keeps those still moving.
pub fn step(state: &mut State, now: Instant) {
    if state.anim_clock.running.is_empty() {
        return;
    }
    state.anim_clock.stepped = Some(now);
    for a in std::mem::take(&mut state.anim_clock.running) {
        // A step may start its own or another animation again (`animate`).
        if a.step(state, now) && !state.anim_clock.running.contains(&a) {
            state.anim_clock.running.push(a);
        }
    }
}

/// Sets each tree's opacity to its fade's level at `now` and asks a frame on its own output (one at
/// opacity 0 draws on none) when it changed; whether one still fades.
pub fn pose_fades(
    state: &mut State,
    now: Instant,
    fades: &[(TreeId, Output, reprisekit::anim::HoverFade)],
) -> bool {
    let levels: Vec<_> = (fades.iter())
        .map(|(tree, output, fade)| (*tree, output.clone(), fade.level(now)))
        .collect();
    pose_levels(state, &levels);
    fades.iter().any(|(_, _, f)| !f.settled(now))
}

/// [`pose_fades`] with each tree's opacity given.
pub fn pose_levels(state: &mut State, levels: &[(TreeId, Output, f32)]) {
    let mut moved = Vec::new();
    let mut on: Vec<Output> = Vec::new();
    for (tree, output, level) in levels {
        if state.scene.opacity(*tree) != Some(*level) {
            state.scene.set_opacity(*tree, *level);
            moved.push((*tree).into());
            if !on.contains(output) {
                on.push(output.clone());
            }
        }
    }
    state.redraw_nodes(on, &moved);
}

fn arm_fallback(state: &mut State) {
    if state.anim_clock.fallback.is_some() {
        return;
    }
    let token = state
        .handle
        .insert_source(Timer::from_duration(FALLBACK), |_, _, state| {
            let now = now();
            let quiet =
                (state.anim_clock.stepped).map_or(FALLBACK, |t| now.saturating_duration_since(t));
            if quiet < FALLBACK && !state.anim_clock.running.is_empty() {
                return TimeoutAction::ToDuration(FALLBACK - quiet);
            }
            step(state, now);
            if state.anim_clock.running.is_empty() {
                state.anim_clock.fallback = None;
                TimeoutAction::Drop
            } else {
                TimeoutAction::ToDuration(FALLBACK)
            }
        });
    match token {
        Ok(t) => state.anim_clock.fallback = Some(t),
        Err(e) => log::warn!("animation fallback timer: {}", e.error),
    }
}

/// Asserts that `a` runs, that a frame at `from`, a time before its end, asks the next one on
/// exactly the outputs named `on`, and that a frame at `end` settles it, leaving nothing to ask on
/// the frame after. `from` is a time the test took, so a slow host cannot step past the end. The
/// other running animations hold still.
#[cfg(test)]
pub fn assert_steps_until(state: &mut State, a: Anim, on: &[&str], from: Instant, end: Instant) {
    assert!(state.anim_clock.running(a), "{a:?} runs");
    crate::backend::take_asks();
    step_one(state, a, from);
    assert_eq!(
        crate::backend::take_asked_outputs(),
        on,
        "{a:?} asks the next frame"
    );
    assert!(
        state.anim_clock.running(a),
        "{a:?} still runs before its end"
    );
    step_one(state, a, end);
    assert!(!state.anim_clock.running(a), "{a:?} settles at its end");
    crate::backend::take_asks();
    step_one(state, a, end + Duration::from_millis(1));
    assert_eq!(
        crate::backend::take_asks(),
        [],
        "a frame after its end asks none"
    );
}

/// A fade fading in from nothing at `at`.
#[cfg(test)]
pub fn fading_in(at: Instant, in_ms: u32, out_ms: u32) -> reprisekit::anim::HoverFade {
    let mut f = reprisekit::anim::HoverFade::default();
    f.set(true, at, in_ms, out_ms);
    f
}

/// A fade half way, toward lit when `lit`, that holds still until an hour from now: a test
/// stepping before then sees it at 0.5 however slow the host is.
#[cfg(test)]
pub fn half_fade(lit: bool, in_ms: u32, out_ms: u32) -> reprisekit::anim::HoverFade {
    let later = Instant::now() + Duration::from_secs(3600);
    let mut f = fading_in(later, in_ms, out_ms);
    let half = later + Duration::from_millis(u64::from(in_ms / 2));
    f.set(false, half, in_ms, out_ms);
    f.set(lit, half, in_ms, out_ms);
    f
}

/// Steps `a` alone at `now`, if it runs.
#[cfg(test)]
fn step_one(state: &mut State, a: Anim, now: Instant) {
    let Some(n) = state.anim_clock.running.iter().position(|&r| r == a) else {
        return;
    };
    state.anim_clock.running.remove(n);
    if a.step(state, now) && !state.anim_clock.running.contains(&a) {
        state.anim_clock.running.push(a);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_animation_steps_on_the_fallback_when_no_frame_does() {
        let mut config = crate::config::Config::default();
        config.effects.hover_fade = true;
        let mut h = crate::harness::Harness::with_config(config);
        h.output("TEST-1", 1024, 768);
        let mut c = h.connect();
        let t = h.map_toplevel(&mut c, "test.app", 300, 200);
        h.state.win_mut(t.id).unwrap().hot = Some(reprisekit::frame::CaptionButton::Close);
        h.state.glow_to_hot(t.id);
        assert!(h.state.anim_clock.running(Anim::Hover));
        h.until("the fade settles with no frame drawn", |s| {
            !s.anim_clock.running(Anim::Hover)
        });
        assert_eq!(
            h.state.win(t.id).unwrap().glow[2].level(Instant::now()),
            1.0,
            "the close button's glow ends lit"
        );
    }
}
