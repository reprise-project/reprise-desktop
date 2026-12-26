//! Effect shaders compile when first drawn with, so a session holds only the programs it uses. A
//! warm-up after the first frame compiles the ones the config draws with, one at a time, so a
//! switcher or saver opening later does not stall.
//!
//! Mesa keeps 5.7 MB of compiler tables from the first compile until told to let go of them, which
//! each made effect and the end of the warm-up do.

use std::cell::RefCell;
use std::time::{Duration, Instant};

use smithay::backend::renderer::gles::{GlesError, GlesRenderer, GlesTexture};
use smithay::backend::renderer::{ContextId, Renderer};
use smithay::reexports::calloop::timer::TimeoutAction;

use crate::compositor::State;
use crate::config::Config;

/// From the first frame to the warm-up.
const WARM_AFTER: Duration = Duration::from_secs(3);
/// Between two warm-up steps.
const NEXT_STEP: Duration = Duration::from_millis(250);

/// Made on the first [`Self::get`]. A failed compile is kept, so it is tried and logged once; a
/// context that does not activate is tried again.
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
    /// `what` names the shaders in the log; `failed` hears of a `make` that failed.
    pub fn get(
        &self,
        renderer: &mut GlesRenderer,
        what: &str,
        make: impl FnOnce(&mut GlesRenderer) -> Result<T, GlesError>,
        failed: impl FnOnce(GlesError),
    ) -> Option<T> {
        let context = renderer.context_id();
        let made = || {
            let fx = make(renderer);
            release_compiler(renderer);
            fx
        };
        self.get_on(context, what, made, failed)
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
        *self.0.borrow_mut() = Some(Made { context, fx: fx.clone() });
        fx
    }

    /// Makes nothing.
    pub fn made(&self) -> Option<T> {
        self.0.borrow().as_ref().and_then(|m| m.fx.clone())
    }
}

/// Frees the compiler's tables; the next compile builds them again.
pub fn release_compiler(renderer: &mut GlesRenderer) {
    // SAFETY: the context is current in `with_context`, and linked programs outlive the compiler.
    let released = renderer.with_context(|gl| unsafe { gl.ReleaseShaderCompiler() });
    if let Err(e) = released {
        log::debug!("shaders: the compiler was not released: {e}");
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

/// In the order they are warmed.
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
        (Effect::Strokes, matches!(config.screensaver.kind, Kind::Starfield | Kind::Mystify)),
    ]
    .into_iter()
    .filter_map(|(e, on)| on.then_some(e))
    .collect()
}

/// The first drawn frame schedules the warm-up, which at its end lets go of the compiler.
pub fn rendered(state: &mut State) {
    let Some(b) = state.backend.as_mut().filter(|b| !b.warmed) else {
        return;
    };
    b.warmed = true;
    let mut left = wanted(&state.config).into_iter();
    crate::timers::every(&state.handle, WARM_AFTER, move |state| {
        let State { backend, glass, water, .. } = state;
        let Some(b) = backend.as_mut() else {
            return TimeoutAction::Drop;
        };
        if let Some(effect) = left.next() {
            make(glass, water, &mut b.renderer, effect);
            return TimeoutAction::ToDuration(NEXT_STEP);
        }
        release_compiler(&mut b.renderer);
        reprisefs::malloc::trim();
        TimeoutAction::Drop
    });
}

/// Does nothing when they were already made or tried.
pub fn make(
    glass: &crate::glass::GlassCtx,
    water: &crate::waterview::WaterCtx,
    renderer: &mut GlesRenderer,
    effect: Effect,
) {
    match effect {
        Effect::Glass => drop(glass.glass_fx(renderer)),
        Effect::Flip => {
            drop(glass.flip_fx(renderer));
            drop(crate::dimfold::dim_fx(renderer));
        }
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
        assert_eq!(made.get_on(context.clone(), "test", || Ok(7), not_reported), Some(7));
        let again =
            made.get_on(context.clone(), "test", || unreachable!("made once"), not_reported);
        assert_eq!(again, Some(7));
        assert_eq!(made.made(), Some(7));
        let failed: OnNeed<u8> = OnNeed::default();
        let mut reported = 0;
        let link = || Err(GlesError::ProgramLinkError);
        assert_eq!(failed.get_on(context.clone(), "test", link, |_| reported += 1), None);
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
            Err(GlesError::ContextActivationError(MakeCurrentError::from(EGLError::ContextLost)))
        };
        assert_eq!(fx.get_on(context.clone(), "test", lost, not_reported), None);
        assert_eq!(fx.get_on(context, "test", || Ok(7), not_reported), Some(7));
    }

    #[test]
    fn a_new_context_makes_the_shaders_again() {
        let fx = OnNeed::default();
        assert_eq!(fx.get_on(ContextId::new(), "test", || Ok(1), not_reported), Some(1));
        assert_eq!(fx.get_on(ContextId::new(), "test", || Ok(2), not_reported), Some(2));
    }

    fn config(toml: &str) -> Config {
        Config::parse(toml).unwrap()
    }

    #[test]
    fn a_config_wants_the_effects_it_can_show() {
        use Effect::*;
        let glass = "[appearance]\ninterface = \"glass\"\n";
        let no_flip = format!("{glass}[switcher]\nflip = false");
        for (text, effects) in [
            ("[appearance]\ninterface = \"classic\"", &[][..]),
            ("[appearance]\ninterface = \"blue\"", &[]),
            (glass, &[Glass, Flip]),
            (&no_flip, &[Glass]),
            (
                "[wallpaper]\nwater = \"calm\"\n[screensaver]\nname = \"mystify\"",
                &[Ripples, Strokes],
            ),
            // The lock cover of a fluid desktop ripples.
            (
                "[wallpaper]\nwater = \"ink\"\n[screensaver]\nname = \"starfield\"",
                &[Ripples, Fluid, Strokes],
            ),
        ] {
            assert_eq!(wanted(&config(text)), effects, "{text}");
        }
    }

    #[test]
    fn a_warm_up_compiles_only_what_the_config_draws_with() {
        let mut renderer = reprisefx::headless::renderer();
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
        assert_eq!(glass.compiled(), [false, false, true], "a stroke saver's shader");
    }

    #[cfg(target_env = "gnu")]
    fn heap_in_use() -> usize {
        // SAFETY: mallinfo2 only reads the allocator's counters, under its own locks.
        unsafe { libc::mallinfo2() }.uordblks
    }

    #[cfg(target_env = "gnu")]
    #[test]
    fn a_made_effect_leaves_no_compiler_tables_in_the_heap() {
        // The heap's size is the whole process's.
        const ALONE: &str = "REPRISE_COMPILER_TEST_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let name = "shaders::tests::a_made_effect_leaves_no_compiler_tables_in_the_heap";
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", name, "--quiet"])
                .env(ALONE, "1")
                .status()
                .unwrap();
            assert!(status.success(), "the test passes in a process of its own");
            return;
        }
        const TABLES: usize = 3 << 20;
        let mut renderer = reprisefx::headless::renderer();
        let freed = |renderer: &mut GlesRenderer| {
            let before = heap_in_use();
            release_compiler(renderer);
            before.saturating_sub(heap_in_use())
        };
        let kept = freed(&mut renderer);
        if kept < TABLES {
            return reprisekit::pins::skipped("the GL driver keeps no compiler tables");
        }
        let glass = crate::glass::GlassCtx::new();
        let water = crate::waterview::WaterCtx::new();
        make(&glass, &water, &mut renderer, Effect::Glass);
        assert_eq!(glass.compiled(), [true, false, false]);
        let left = freed(&mut renderer);
        assert!(left < TABLES, "{left} bytes of the compiler's {kept} were left");
    }
}
