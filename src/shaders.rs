//! The effect shaders compile on the first frame that draws with them, so a session holds
//! programs only for the effects it has drawn with or its config draws with. A few seconds after
//! the first frame is on screen, and after a config change, the effects the config draws with
//! compile ahead of use, one at a time, so a switcher or saver opening later and a
//! compositor-driven fade do not stall. A compile waits until every output has been quiet for
//! `QUIET` with no frame due within it; an output that never goes quiet (a water desktop, a
//! video, a stream) gets one only between frames once the warm-up has waited `PATIENCE`.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use smithay::backend::renderer::gles::{GlesError, GlesRenderer, GlesTexture};
use smithay::backend::renderer::{ContextId, Renderer};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};

use crate::compositor::State;
use crate::config::Config;

/// How long after the first frame or a config change the warm-up starts.
const WARM_AFTER: Duration = Duration::from_secs(3);
/// How long a warm-up step waits while an output draws, and between two steps.
const NEXT_TRY: Duration = Duration::from_millis(250);
/// How long every output must have shown no frame, and have none due, before a compile: a video
/// or a timed animation leaves shorter gaps between its frames.
const QUIET: Duration = Duration::from_millis(500);
/// How long one compile waits for `QUIET` before it takes any gap with no frame asked or in
/// flight.
const PATIENCE: Duration = Duration::from_secs(5);

/// An effect's shaders, made on the renderer's context the first time something asks for them. A
/// failed compile or link is kept, so it is tried and logged once; a context that does not
/// activate leaves nothing kept, so the next ask tries again.
pub struct OnNeed<T>(RefCell<Option<Made<T>>>);

struct Made<T> {
    context: ContextId<GlesTexture>,
    fx: Option<T>,
}

impl<T> Default for OnNeed<T> {
    fn default() -> Self {
        OnNeed(RefCell::new(None))
    }
}

impl<T: Clone> OnNeed<T> {
    /// The shaders on `renderer`'s context, made by `make` on the first call; `what` names them in
    /// the log and `failed` reports a make that failed.
    pub fn get(
        &self,
        renderer: &mut GlesRenderer,
        what: &str,
        make: impl FnOnce(&mut GlesRenderer) -> Result<T, GlesError>,
        failed: impl FnOnce(GlesError),
    ) -> Option<T> {
        let context = renderer.context_id();
        self.get_on(context, what, || make(renderer), failed)
    }

    fn get_on(
        &self,
        context: ContextId<GlesTexture>,
        what: &str,
        make: impl FnOnce() -> Result<T, GlesError>,
        failed: impl FnOnce(GlesError),
    ) -> Option<T> {
        if let Some(made) = self.0.borrow().as_ref().filter(|m| m.context == context) {
            return made.fx.clone();
        }
        let started = Instant::now();
        let fx = match make() {
            Ok(fx) => {
                log::info!("{what}: shaders compiled in {:.1?}", started.elapsed());
                Some(fx)
            }
            Err(GlesError::ContextActivationError(e)) => {
                log::debug!("{what}: shaders not compiled, the GL context did not activate: {e}");
                return None;
            }
            Err(e) => {
                failed(e);
                None
            }
        };
        *self.0.borrow_mut() = Some(Made {
            context,
            fx: fx.clone(),
        });
        fx
    }

    /// The shaders if they were made, without making them.
    pub fn made(&self) -> Option<T> {
        self.0.borrow().as_ref().and_then(|m| m.fx.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Glass,
    Flip,
    Strokes,
    Ripples,
    Fluid,
}

/// The effects `config` draws with, in the order they are warmed.
pub fn wanted(config: &Config) -> Vec<Effect> {
    use reprisekit::saver::Kind;
    let water = config.wallpaper.water;
    [
        (Effect::Glass, crate::glass::wanted(config)),
        (Effect::Ripples, water != reprisekit::water::Water::Off),
        (Effect::Fluid, water.is_fluid()),
        (
            Effect::Flip,
            config.switcher.flip && config.interface == reprisekit::interface::Interface::Glass,
        ),
        (
            Effect::Strokes,
            matches!(config.screensaver.kind, Kind::Starfield | Kind::Mystify),
        ),
    ]
    .into_iter()
    .filter_map(|(e, on)| on.then_some(e))
    .collect()
}

/// The warm-up last scheduled: the effects it compiles, and its generation, which a later
/// warm-up's replaces so the earlier one stops.
pub struct Warm {
    wanted: Vec<Effect>,
    generation: u64,
}

/// After a frame was drawn: the first one schedules the warm-up.
pub fn rendered(state: &mut State) {
    if state.backend.as_ref().is_some_and(|b| b.warm.is_none()) {
        schedule(state);
    }
}

/// After a config reload: once a frame was drawn, warm what the new config draws with.
pub fn config_changed(state: &mut State) {
    let wanted = wanted(&state.config);
    let warm = state.backend.as_ref().and_then(|b| b.warm.as_ref());
    if warm.is_some_and(|w| w.wanted != wanted) {
        schedule(state);
    }
}

fn schedule(state: &mut State) {
    let wanted = wanted(&state.config);
    let Some(b) = state.backend.as_mut() else {
        return;
    };
    let generation = b.warm.as_ref().map_or(0, |w| w.generation + 1);
    b.warm = Some(Warm {
        wanted: wanted.clone(),
        generation,
    });
    if wanted.is_empty() {
        return;
    }
    let mut left = wanted;
    let mut since = None;
    let timer = Timer::from_duration(WARM_AFTER);
    let inserted = state.handle.insert_source(timer, move |_, _, state| {
        step(state, generation, &mut left, &mut since)
    });
    if let Err(e) = inserted {
        log::warn!("shaders: no warm-up: {}", e.error);
    }
}

/// Compile the next of `left` unless a later warm-up replaced this one or an output is drawing;
/// `since` is when the next compile began waiting.
fn step(
    state: &mut State,
    generation: u64,
    left: &mut Vec<Effect>,
    since: &mut Option<Instant>,
) -> TimeoutAction {
    let State {
        backend,
        glass,
        water,
        virtual_outputs,
        ..
    } = state;
    let Some(b) = backend.as_mut() else {
        return TimeoutAction::Drop;
    };
    if b.warm.as_ref().map(|w| w.generation) != Some(generation) || left.is_empty() {
        return TimeoutAction::Drop;
    }
    let now = Instant::now();
    let quiet = quiet_for(now.saturating_duration_since(*since.get_or_insert(now)));
    if b.drawing(now, quiet) || crate::virtualout::drawing(virtual_outputs, now, quiet) {
        return TimeoutAction::ToDuration(NEXT_TRY);
    }
    *since = None;
    make(glass, water, &mut b.renderer, left.remove(0));
    if left.is_empty() {
        TimeoutAction::Drop
    } else {
        TimeoutAction::ToDuration(NEXT_TRY)
    }
}

/// The quiet a compile that has waited `waited` asks of every output: none after `PATIENCE`.
fn quiet_for(waited: Duration) -> Duration {
    if waited < PATIENCE {
        QUIET
    } else {
        Duration::ZERO
    }
}

/// Whether an output counts as drawing for a compile that asks `quiet` of it: a frame `asked`
/// for or in flight, one due at `next` within `quiet` of `now`, or one shown at `last` within
/// `quiet` before it.
pub fn busy(
    asked: bool,
    next: Option<Instant>,
    last: Option<Instant>,
    now: Instant,
    quiet: Duration,
) -> bool {
    asked
        || next.is_some_and(|t| t.saturating_duration_since(now) < quiet)
        || last.is_some_and(|t| now.saturating_duration_since(t) < quiet)
}

/// Compile `effect`'s shaders on `renderer` unless they were already made or tried.
pub fn make(
    glass: &crate::glass::GlassCtx,
    water: &crate::waterview::WaterCtx,
    renderer: &mut GlesRenderer,
    effect: Effect,
) {
    match effect {
        Effect::Glass => drop(glass.glass_fx(renderer)),
        Effect::Flip => drop(glass.flip_fx(renderer)),
        Effect::Strokes => drop(glass.stroke_fx(renderer)),
        Effect::Ripples => drop(water.ripples_fx(renderer)),
        Effect::Fluid => drop(water.fluid_fx(renderer)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn not_reported(e: GlesError) {
        panic!("reported {e}")
    }

    #[test]
    fn a_made_effect_is_kept_and_a_failed_one_is_not_tried_again() {
        let context = ContextId::new();
        let made = OnNeed::default();
        assert_eq!(made.made(), None);
        assert_eq!(
            made.get_on(context.clone(), "test", || Ok(7), not_reported),
            Some(7)
        );
        let again = made.get_on(
            context.clone(),
            "test",
            || unreachable!("made once"),
            not_reported,
        );
        assert_eq!(again, Some(7));
        assert_eq!(made.made(), Some(7));
        let failed: OnNeed<u8> = OnNeed::default();
        let mut reported = 0;
        let link = || Err(GlesError::ProgramLinkError);
        assert_eq!(
            failed.get_on(context.clone(), "test", link, |_| reported += 1),
            None
        );
        let again = failed.get_on(context, "test", || unreachable!("tried once"), not_reported);
        assert_eq!(again, None);
        assert_eq!(reported, 1);
        assert_eq!(failed.made(), None);
    }

    #[test]
    fn a_context_that_did_not_activate_is_tried_again() {
        use smithay::backend::egl::{EGLError, MakeCurrentError};
        let context = ContextId::new();
        let fx = OnNeed::default();
        let lost = || {
            Err(GlesError::ContextActivationError(MakeCurrentError::from(
                EGLError::ContextLost,
            )))
        };
        assert_eq!(fx.get_on(context.clone(), "test", lost, not_reported), None);
        assert_eq!(fx.get_on(context, "test", || Ok(7), not_reported), Some(7));
    }

    #[test]
    fn a_new_context_makes_the_shaders_again() {
        let fx = OnNeed::default();
        assert_eq!(
            fx.get_on(ContextId::new(), "test", || Ok(1), not_reported),
            Some(1)
        );
        assert_eq!(
            fx.get_on(ContextId::new(), "test", || Ok(2), not_reported),
            Some(2)
        );
    }

    fn config(toml: &str) -> Config {
        Config::parse(toml).unwrap()
    }

    #[test]
    fn classic_with_water_off_and_the_blank_saver_wants_no_effect() {
        assert_eq!(wanted(&config("[appearance]\ninterface = \"classic\"")), []);
        assert_eq!(wanted(&config("[appearance]\ninterface = \"blue\"")), []);
    }

    #[test]
    fn glass_wants_its_blur_and_the_3d_switcher() {
        let glass = "[appearance]\ninterface = \"glass\"\n";
        assert_eq!(wanted(&config(glass)), [Effect::Glass, Effect::Flip]);
        let no_flip = config(&format!("{glass}[switcher]\nflip = false"));
        assert_eq!(wanted(&no_flip), [Effect::Glass]);
    }

    #[test]
    fn water_and_a_stroke_saver_are_wanted_under_any_interface() {
        let calm = config("[wallpaper]\nwater = \"calm\"\n[screensaver]\nname = \"mystify\"");
        assert_eq!(wanted(&calm), [Effect::Ripples, Effect::Strokes]);
        let ink = config("[wallpaper]\nwater = \"ink\"\n[screensaver]\nname = \"starfield\"");
        assert_eq!(
            wanted(&ink),
            [Effect::Ripples, Effect::Fluid, Effect::Strokes],
            "a fluid desktop's lock cover ripples"
        );
    }

    #[test]
    fn an_output_is_busy_until_quiet_and_a_far_frame_timer_or_a_patient_compile_ignores_it() {
        let now = Instant::now();
        let ms = Duration::from_millis;
        let quiet = quiet_for(ms(0));
        assert_eq!(quiet, QUIET);
        assert!(busy(true, None, None, now, quiet), "a frame asked for");
        assert!(
            busy(false, Some(now + ms(100)), None, now, quiet),
            "a step due soon"
        );
        assert!(
            !busy(false, Some(now + ms(2000)), None, now, quiet),
            "a timer firing in 2 s leaves a gap"
        );
        assert!(
            busy(false, None, Some(now - ms(100)), now, quiet),
            "just flipped"
        );
        assert!(
            !busy(false, None, Some(now - QUIET), now, quiet),
            "quiet for 500 ms"
        );
        let patient = quiet_for(PATIENCE);
        assert_eq!(patient, Duration::ZERO);
        assert!(
            !busy(false, Some(now), Some(now), now, patient),
            "after waiting 5 s only a frame asked or in flight holds a compile back"
        );
        assert!(busy(true, None, None, now, patient));
    }

    #[test]
    fn a_warm_up_compiles_only_what_the_config_draws_with() {
        let mut renderer = match reprisefx::headless::renderer() {
            Ok(r) => r,
            Err(e) => return reprisekit::pins::skipped(&e),
        };
        let glass = crate::glass::GlassCtx::new();
        let water = crate::waterview::WaterCtx::new();
        let classic =
            config("[appearance]\ninterface = \"classic\"\n[wallpaper]\nwater = \"calm\"");
        for effect in wanted(&classic) {
            make(&glass, &water, &mut renderer, effect);
        }
        assert_eq!(glass.compiled(), [false; 3], "glass, 3D switcher, savers");
        assert_eq!(water.compiled(), [true, false], "ripples, fluid");
        let starfield = config("[screensaver]\nname = \"starfield\"");
        for effect in wanted(&starfield) {
            make(&glass, &water, &mut renderer, effect);
        }
        assert_eq!(
            glass.compiled(),
            [false, false, true],
            "a stroke saver's shader"
        );
    }
}
