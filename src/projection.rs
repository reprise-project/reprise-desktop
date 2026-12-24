//! Applying a `Projection` (Extend, Duplicate, Only 1, Only 2) from the display switcher: the heads
//! as `repriseconf::projection` plans them, run through `State::apply_head` once modes settle, then
//! saved as the connected set's layout. A side-by-side arrangement is saved before it is left, so
//! the copy or Only saved over it keeps it to extend back to.

use std::time::Duration;

use repriseconf::projection::{self, Home, Mode, Projection, Screen};
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::utils::Transform;

use crate::backend::HeadState;
use crate::compositor::State;
use crate::output::HeadRequest;

/// How long a pick waits for modes to settle (a modeset still committing) before it is dropped.
const SETTLE_TRIES: u32 = 40;
const SETTLE_STEP: Duration = Duration::from_millis(50);

fn screen(h: &HeadState, home: Home) -> Screen {
    let o = &h.output;
    let at = o.current_location();
    Screen {
        name: o.name(),
        modes: (h.modes.iter())
            .map(|m| Mode {
                width: m.width,
                height: m.height,
                refresh_mhz: m.refresh_mhz,
                preferred: m.preferred,
            })
            .collect(),
        current: h.current.filter(|_| h.enabled),
        enabled: h.enabled,
        position: (at.x, at.y),
        scale: o.current_scale().fractional_scale(),
        turned: matches!(
            o.current_transform(),
            Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
        ),
        home,
    }
}

impl State {
    /// The connected monitors as the switcher counts them, in the Display page's order.
    fn screens(&self) -> (Vec<HeadState>, Vec<Screen>) {
        let heads = crate::backend::heads(self);
        let screens = heads.iter().map(|h| screen(h, Home::default())).collect();
        (heads, screens)
    }

    /// Save the connected monitors' arrangement while it is side by side, so a copy or Only saved
    /// over it keeps it (`displays::Layouts::put`).
    pub fn save_side_by_side(&mut self) {
        let (_, screens) = self.screens();
        if screens.len() >= 2 && projection::current(&screens) == Projection::Extend {
            self.save_layout();
        }
    }

    /// What the monitors show now, and how many are connected.
    pub fn projection(&self) -> (Projection, usize) {
        let (_, screens) = self.screens();
        (projection::current(&screens), screens.len())
    }

    /// An Only pick `heads` show already because the closed lid holds the panel out: the panel
    /// stays off when the lid opens.
    fn keep_only(&mut self, p: Projection, heads: &[HeadState]) {
        let held: Vec<String> = (heads.iter())
            .map(|h| h.output.name())
            .filter(|name| crate::power::lid_took(self, name))
            .collect();
        if held.is_empty() || !matches!(p, Projection::Only(_)) {
            return;
        }
        for name in &held {
            crate::power::lid_forgets(self, name);
        }
        self.save_layout();
    }

    /// Run `p` on the connected monitors and save the result as their layout; a pick of what they
    /// show already changes at most what the closed lid's panel does as it opens (`keep_only`).
    pub fn project(&mut self, p: Projection) {
        self.project_when_settled(p, SETTLE_TRIES);
    }

    fn project_when_settled(&mut self, p: Projection, tries: u32) {
        if !crate::backend::session_active(self) {
            log::info!("display switcher: the session is off its seat, {p:?} is dropped");
            return;
        }
        if !crate::backend::modes_settle(self) {
            if tries == 0 {
                log::warn!("display switcher: displays busy, {p:?} is dropped");
                return;
            }
            let retry = Timer::from_duration(SETTLE_STEP);
            let armed = self.handle.insert_source(retry, move |_, _, state| {
                state.project_when_settled(p, tries - 1);
                TimeoutAction::Drop
            });
            if let Err(e) = armed {
                log::warn!("display switcher timer: {}", e.error);
            }
            return;
        }
        let heads = crate::backend::heads(self);
        let homes = self.display_homes(&heads);
        let screens: Vec<Screen> = (heads.iter().zip(homes))
            .map(|(h, home)| screen(h, home))
            .collect();
        let primary = self.primary_name();
        let Some(plan) = projection::plan(&screens, primary, p) else {
            log::info!("display switcher: {p:?} needs more monitors");
            return;
        };
        if projection::current(&screens) == p {
            self.keep_only(p, &heads);
            return;
        }
        let mut reqs: Vec<(HeadState, HeadRequest)> = (heads.into_iter().zip(plan))
            .map(|(h, w)| {
                let req = HeadRequest {
                    enabled: w.enabled,
                    mode: w.mode.filter(|&i| !h.enabled || Some(i) != h.current),
                    position: Some(w.position),
                    transform: h.output.current_transform(),
                    scale: w.scale,
                    adaptive_sync: None,
                };
                (h, req)
            })
            .collect();
        reqs.sort_by_key(|(_, r)| !r.enabled);
        log::info!("display switcher: {p:?}");
        self.save_side_by_side();
        for (h, req) in &reqs {
            if !req.enabled {
                crate::power::lid_forgets(self, &h.output.name());
            }
            if !self.apply_head(&h.output, req) {
                log::warn!("display switcher: {} refused {p:?}", h.output.name());
                break;
            }
        }
        self.update_layout();
        self.handle.insert_idle(|state| state.save_layout());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use smithay::output::Output;

    fn pair(second: (i32, i32)) -> (Harness, Output, Output) {
        let mut h = Harness::new();
        let a = h.head("DP-1", 1920, 1080);
        let b = h.head("DP-2", second.0, second.1);
        assert_eq!(h.state.projection(), (Projection::Extend, 2));
        (h, a, b)
    }

    fn project(h: &mut Harness, p: Projection) {
        h.state.project(p);
        h.dispatch();
        crate::state::flush();
    }

    fn saved_places(h: &Harness) -> Vec<(i32, i32)> {
        let text = std::fs::read_to_string(&h.state.saved_layouts.path).unwrap_or_default();
        let layouts = repriseconf::displays::Layouts::parse(&text);
        (layouts.list.iter())
            .flat_map(|l| l.monitors.iter().map(|(_, m)| m.position))
            .collect()
    }

    #[test]
    fn duplicate_is_saved_as_the_pairs_layout() {
        let (mut h, a, b) = pair((1920, 1080));
        project(&mut h, Projection::Duplicate);
        assert_eq!(h.state.projection().0, Projection::Duplicate);
        assert_eq!(b.current_location(), a.current_location());
        assert_eq!(saved_places(&h), [(0, 0), (0, 0)]);
    }

    #[test]
    fn extend_after_duplicate_puts_the_displays_side_by_side_again() {
        let (mut h, a, b) = pair((1920, 1080));
        project(&mut h, Projection::Duplicate);
        project(&mut h, Projection::Extend);
        assert_eq!(h.state.projection().0, Projection::Extend);
        assert_eq!((b.current_location().x, b.current_location().y), (1920, 0));
        assert_eq!(h.state.own_outputs(), [a, b]);
        assert_eq!(h.state.bars.len(), 2);
    }

    #[test]
    fn extend_after_duplicate_puts_each_display_back_at_its_place_and_scale() {
        let (mut h, a, b) = pair((1920, 1080));
        let head = |at: (i32, i32), scale: f64| HeadRequest {
            enabled: true,
            mode: None,
            position: Some(at),
            transform: Transform::Normal,
            scale,
            adaptive_sync: None,
        };
        assert!(h.state.apply_head(&a, &head((0, 0), 2.0)));
        assert!(h.state.apply_head(&b, &head((0, 540), 1.0)));
        h.state.update_layout();
        project(&mut h, Projection::Duplicate);
        assert_eq!(
            b.current_scale().fractional_scale(),
            2.0,
            "the primary's scale"
        );
        project(&mut h, Projection::Extend);
        assert_eq!(h.state.projection().0, Projection::Extend);
        assert_eq!((b.current_location().x, b.current_location().y), (0, 540));
        assert_eq!(b.current_scale().fractional_scale(), 1.0);
        assert_eq!(a.current_scale().fractional_scale(), 2.0);
    }

    #[test]
    fn after_only_2_extend_puts_both_home_and_duplicate_copies_the_second() {
        let (mut h, a, b) = pair((1920, 1080));
        let head = |at: (i32, i32), scale: f64| HeadRequest {
            enabled: true,
            mode: None,
            position: Some(at),
            transform: Transform::Normal,
            scale,
            adaptive_sync: None,
        };
        assert!(h.state.apply_head(&a, &head((0, 0), 2.0)));
        assert!(h.state.apply_head(&b, &head((960, 0), 1.0)));
        h.state.update_layout();
        project(&mut h, Projection::Only(1));
        assert_eq!(h.state.saved_primary(), Some("DP-1"), "kept while off");
        assert_eq!(h.state.console_primary(), Some(b.clone()), "DP-2 stands in");
        project(&mut h, Projection::Extend);
        assert_eq!(a.current_location().x, 0);
        assert_eq!(b.current_location().x, 960, "DP-2 at its home");
        assert_eq!(h.state.console_primary(), Some(a));
        project(&mut h, Projection::Only(1));
        project(&mut h, Projection::Duplicate);
        assert_eq!(h.state.projection().0, Projection::Duplicate);
        assert_eq!(b.current_location().x, 960, "DP-2 copied at its place");
        assert_eq!(
            b.current_scale().fractional_scale(),
            1.0,
            "DP-2's scale, not DP-1's"
        );
    }

    #[test]
    fn only_2_turns_the_first_display_off_and_only_1_brings_it_back() {
        let (mut h, a, b) = pair((1920, 1080));
        project(&mut h, Projection::Only(1));
        assert_eq!(h.state.projection(), (Projection::Only(1), 2));
        assert_eq!(h.state.scene.outputs(), std::slice::from_ref(&b));
        project(&mut h, Projection::Only(0));
        assert_eq!(h.state.projection().0, Projection::Only(0));
        assert_eq!(h.state.scene.outputs(), [a]);
    }

    #[test]
    fn settings_primary_is_the_one_the_switcher_extends_from() {
        let (mut h, a, b) = pair((1920, 1080));
        project(&mut h, Projection::Duplicate);
        assert!(h.state.set_primary("DP-2"));
        h.dispatch();
        crate::state::flush();
        assert_eq!(h.state.saved_primary(), Some("DP-2"));
        project(&mut h, Projection::Extend);
        assert_eq!(b.current_location().x, 0);
        assert_eq!(a.current_location().x, 1920);
        assert!(!h.state.set_primary("HDMI-A-9"), "not shown");
    }

    #[test]
    fn a_reload_of_outputs_keeps_the_saved_primary_unless_it_moves_primary() {
        let (mut h, _, _) = pair((1920, 1080));
        assert!(h.state.set_primary("DP-2"));
        let reload = |h: &mut Harness, primary: bool| {
            let old = h.state.config.clone();
            h.state.config.outputs = vec![crate::config::OutputConfig {
                name: "DP-1".into(),
                scale: Some(1.0),
                mode: None,
                adaptive_sync: None,
                transform: Default::default(),
                position: (!primary).then_some((0, 1080)),
                primary,
                icc_profile: None,
            }];
            h.state.apply_output_config(&old);
            h.dispatch();
            crate::state::flush();
        };
        reload(&mut h, false);
        assert_eq!(h.state.saved_primary(), Some("DP-2"), "a place edit");
        reload(&mut h, true);
        assert_eq!(
            h.state.saved_primary(),
            Some("DP-1"),
            "primary = true moved"
        );
    }

    #[test]
    fn primary_moved_with_a_refused_mode_pin_drops_the_saved_primary() {
        let (mut h, a, _) = pair((1920, 1080));
        a.add_mode(smithay::output::Mode {
            size: (2560, 1440).into(),
            refresh: 60_000,
        });
        assert!(h.state.set_primary("DP-2"));
        h.dispatch();
        crate::state::flush();
        let old = h.state.config.clone();
        h.state.config.outputs = vec![crate::config::OutputConfig {
            name: "DP-1".into(),
            scale: Some(1.0),
            mode: Some(crate::config::OutputMode::parse("2560x1440").unwrap()),
            adaptive_sync: None,
            transform: Default::default(),
            position: None,
            primary: true,
            icc_profile: None,
        }];
        h.state.apply_output_config(&old);
        h.dispatch();
        crate::state::flush();
        assert!(
            h.state.mode_refused("DP-1"),
            "the harness refuses every mode"
        );
        assert_eq!(h.state.saved_primary(), None);
        assert_eq!(h.state.console_primary(), Some(a));
    }

    #[test]
    fn one_display_has_nothing_to_extend_or_copy() {
        let mut h = Harness::new();
        let a = h.head("DP-1", 1920, 1080);
        assert_eq!(h.state.projection(), (Projection::Only(0), 1));
        project(&mut h, Projection::Duplicate);
        assert_eq!(h.state.scene.outputs(), [a]);
    }
}
