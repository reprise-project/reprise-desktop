//! `reprise --headless`, for a package's smoke run in a container: no seat, GPU, monitor or
//! input. One virtual screen stands in for a monitor; its frame clock answers frame callbacks and
//! clients map on it from shm buffers, with no renderer.

use smithay::output::Output;

use crate::{compositor::State, virtualout::Kind};

/// Why `reprise --headless` may not start here, or None. With no seat to take, nothing else keeps
/// it off a running session's bus names, theme files and user units. `set` says whether an
/// environment variable is set, `on_bus` and `elsewhere` whether another Reprise session runs.
pub fn refused(
    set: impl Fn(&str) -> bool,
    on_bus: impl FnOnce() -> Option<bool>,
    elsewhere: impl FnOnce() -> bool,
) -> Option<&'static str> {
    if set("WAYLAND_DISPLAY") {
        Some("WAYLAND_DISPLAY is set, so this runs inside a session")
    } else if set("XDG_SESSION_ID") {
        Some("XDG_SESSION_ID is set, so this runs in a login session")
    } else if on_bus() == Some(true) || elsewhere() {
        Some("another Reprise session runs")
    } else {
        None
    }
}

/// [`refused`] for this process.
pub fn refused_here() -> Option<&'static str> {
    refused(
        |v| std::env::var_os(v).is_some_and(|x| !x.is_empty()),
        crate::spawn::another_session_on_bus,
        crate::spawn::another_session_runs_reprise,
    )
}

/// Put the headless screen in the layout, where `backend::init` would scan the connectors. The
/// standby logic stays off (`main` skips `standby::setup`), so no second virtual screen joins it.
pub fn init(state: &mut State) -> Output {
    let spec = crate::standby::spec(None, &state.config.outputs);
    let name = crate::virtualout::next_name(state, Kind::Standby);
    log::info!("headless: no seat, GPU or input; {name} stands in for a monitor");
    let output = crate::virtualout::create(state, &name, spec, Kind::Standby);
    state.output_added(&output);
    output
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use crate::harness::Harness;

    #[test]
    fn headless_is_refused_inside_a_session_or_beside_another_reprise() {
        let none = |_: &str| false;
        let only = |name: &'static str| move |v: &str| v == name;
        assert_eq!(super::refused(none, || Some(false), || false), None);
        assert_eq!(super::refused(none, || None, || false), None, "no bus");
        for var in ["WAYLAND_DISPLAY", "XDG_SESSION_ID"] {
            assert!(
                super::refused(only(var), || None, || false).is_some(),
                "{var}"
            );
        }
        assert!(
            super::refused(none, || Some(true), || false).is_some(),
            "on the bus"
        );
        assert!(
            super::refused(none, || Some(false), || true).is_some(),
            "in logind"
        );
    }

    #[test]
    fn a_window_maps_on_the_headless_screen_and_its_clock_answers_frame_callbacks() {
        let mut h = Harness::new();
        let output = super::init(&mut h.state);
        assert!(crate::backend::is_virtual(&output));
        assert_eq!(h.state.scene.outputs().to_vec(), vec![output.clone()]);
        let mut c = h.connect();
        let top = h.map_toplevel(&mut c, "reprise-notepad", 300, 200);
        assert!(
            h.state.win(top.id).is_some_and(|w| w.mapped),
            "the window maps"
        );
        let ticked = crate::virtualout::last_tick(&h.state, &output);
        let surface = c.side.shells[top.shell].surface.clone();
        let done = c.frame(&surface);
        surface.commit();
        h.roundtrip(&mut c);
        h.run_for(1_100);
        h.roundtrip(&mut c);
        assert!(
            done.load(Ordering::Relaxed),
            "the frame callback is answered within a second"
        );
        assert!(
            crate::virtualout::last_tick(&h.state, &output) > ticked,
            "by a tick"
        );
    }
}
