//! The tray arrow, in looks whose shape has one (`TaskbarShape::tray_arrow`): a click slides the
//! hidden icons out between the arrow and the shown ones, or back in. The pointer leaving the bar's
//! notification area (the arrow, the tray and its well) shuts the run after `IDLE_MS`, each bar on
//! its own timer. A run opened from the keyboard stays out until the pointer has passed over the
//! area and left it, or under auto-hide until the keyboard leaves the bar (`keys_gone`). Looks
//! without the arrow, and bars too short for their icons ([`slides`]), keep the ^ flyout
//! (`trayflyout`).

use std::time::{Duration, Instant};

use reprisekit::{
    anim::{Ease, Tween},
    taskbar::{TaskbarHit, TaskbarShape},
};
use reprisescene::TreeId;
use smithay::output::Output;
use smithay::reexports::calloop::timer::TimeoutAction;

use crate::{animclock::Anim, compositor::State, input::Interaction, taskbarview::Bar};

/// On a Bottom or Top bar; a side bar's run opens and shuts at once.
const SLIDE_MS: u32 = 150;
const IDLE_MS: u64 = 1500;
/// How often the idle timer looks again while a popup holds it.
const HELD_POLL_MS: u64 = 100;

/// Whether bar `tree`'s ^ cell is the inline arrow rather than the flyout's. A bar with tray items
/// folded behind the arrow has no room for the run and opens the flyout in every look.
pub fn slides(state: &State, tree: TreeId) -> bool {
    state.config.theme.taskbar_shape().tray_arrow.is_some()
        && state.bar(tree).is_none_or(|b| b.layout.tray_folded == 0)
}

pub fn hidden(state: &State) -> usize {
    if crate::tray::chevron_shown(state) {
        state.tray.as_ref().map_or(0, |t| t.hidden.len())
    } else {
        0
    }
}

/// How many of `hidden` a run open `reveal` px draws: whole cells only on a Bottom or Top bar, all
/// of them on a side bar. The layout and `tray::bar_icons` must agree on it.
pub fn cells(side: bool, shape: &TaskbarShape, hidden: usize, reveal: i32) -> usize {
    if side {
        if reveal > 0 { hidden } else { 0 }
    } else {
        reprisekit::taskbar::revealed(shape, hidden, reveal)
    }
}

/// An open run shuts at once when `full` is 0, drops at once to a `full` it is past, since the
/// layout draws no more than that, and otherwise slides on to it. True while it moves on from
/// `now`.
fn follow(open: &mut bool, slide: &mut Tween, full: i32, now: Instant) -> bool {
    if !*open {
        return false;
    }
    if full == 0 {
        *open = false;
        *slide = Tween::at(0.0);
        return false;
    }
    let to = f64::from(full);
    if slide.x(now) >= full {
        if slide.target() != to || !slide.settled(now) {
            *slide = Tween::at(to);
        }
    } else if slide.target() != to {
        slide.retarget(to, now, slide.ms());
    }
    !slide.settled(now)
}

/// The release over the arrow ([`release`]) opens or shuts the run.
pub fn press(state: &mut State, tree: TreeId) {
    state.interaction = Interaction::ArrowPress { bar: tree };
    set_held(state, tree, true);
}

/// Held, the arrow draws so only under the pointer, so dragging off shows it released.
pub fn press_moved(state: &mut State, tree: TreeId) {
    let on = on_arrow(state, tree);
    set_look(state, tree, on, on);
}

pub fn release(state: &mut State, tree: TreeId) {
    set_held(state, tree, false);
    if on_arrow(state, tree) {
        toggle(state, tree);
    }
}

fn on_arrow(state: &State, tree: TreeId) -> bool {
    let p = state.pointer_location();
    state.bar(tree).is_some_and(|b| state.bar_hit(b, p.x, p.y) == TaskbarHit::Chevron)
}

/// The run moves the arrow, so it goes to rest once it slid out from under a still pointer. While
/// it is held, `press_moved` owns its look.
fn relight(state: &mut State, tree: TreeId) {
    if matches!(state.interaction, Interaction::ArrowPress { bar } if bar == tree) {
        return;
    }
    let held = state.bar(tree).is_some_and(|b| b.chevron_held);
    set_look(state, tree, on_arrow(state, tree), held);
}

pub fn set_held(state: &mut State, tree: TreeId, held: bool) {
    let hot = state.bar(tree).is_some_and(|b| b.chevron_hot);
    set_look(state, tree, hot, held);
}

fn set_look(state: &mut State, tree: TreeId, hot: bool, held: bool) {
    if let Some(b) =
        (state.bar_mut(tree)).filter(|b| (b.chevron_hot, b.chevron_held) != (hot, held))
    {
        (b.chevron_hot, b.chevron_held) = (hot, held);
        state.redraw_taskbar(tree);
    }
}

/// Enter from the bar keys acts on a bar still sliding in too.
pub fn toggle(state: &mut State, tree: TreeId) {
    let Some(open) = state.bar(tree).map(|b| !b.tray_open) else {
        return;
    };
    set(state, tree, open);
}

fn set(state: &mut State, tree: TreeId, open: bool) {
    let Some((full, side)) = state.bar(tree).map(|b| {
        let side = state.bar_placement(&b.output).edge.is_side();
        (b.layout.run_width, side)
    }) else {
        return;
    };
    let ms = if side { 0 } else { state.config.effects.motion_ms(SLIDE_MS) };
    let now = crate::animclock::now();
    let Some(bar) = state.bar_mut(tree) else {
        return;
    };
    let open = open && full > 0;
    bar.tray_open = open;
    let to = if open { f64::from(full) } else { 0.0 };
    bar.tray_reveal = Tween::new(bar.tray_reveal.value(now), to, now, ms, Ease::Out);
    state.redraw_taskbar(tree);
    state.animate(Anim::TrayReveal);
}

/// Shut every open run at once: the bar moved, or the session locked.
pub fn collapse_all(state: &mut State) {
    let trees: Vec<TreeId> = (state.bars.iter())
        .filter(|b| b.tray_open || b.tray_reveal.x(crate::animclock::now()) != 0)
        .map(|b| b.tree)
        .collect();
    for tree in trees {
        if let Some(bar) = state.bar_mut(tree) {
            bar.tray_open = false;
            bar.tray_reveal = Tween::at(0.0);
        }
        state.redraw_taskbar(tree);
    }
    for (_, t) in std::mem::take(&mut state.bar_shared.reveal_idle) {
        state.handle.remove(t);
    }
}

/// Slides on to the width the new layout opens fully, so a run capped by the bar's room stops where
/// its cells stop. `bar` is out of `state.bars` while it draws.
pub fn follow_layout(state: &mut State, bar: &mut Bar, now: Instant) {
    let full = bar.layout.run_width;
    if follow(&mut bar.tray_open, &mut bar.tray_reveal, full, now) {
        state.animate(Anim::TrayReveal);
    }
}

/// Each bar has its own idle timer: going straight from one's notification area to another's
/// leaves the first one's running. An access click's stand-in press moves nothing.
pub fn hover(state: &mut State, area: Option<TreeId>) {
    if state.access.click_at.is_some() {
        return;
    }
    let was = std::mem::replace(&mut state.bar_shared.tray_pointer, area);
    if was == area {
        return;
    }
    if let Some(tree) = area {
        disarm_idle(state, tree);
    }
    if let Some(tree) = was.filter(|&t| state.bar(t).is_some_and(|b| b.tray_open)) {
        arm_idle(state, tree);
    }
}

fn disarm_idle(state: &mut State, tree: TreeId) {
    let idle = &mut state.bar_shared.reveal_idle;
    if let Some(i) = idle.iter().position(|&(b, _)| b == tree) {
        let (_, t) = idle.swap_remove(i);
        state.handle.remove(t);
    }
}

/// A menu or client popup on the bar's output (`autohideview::popup_on`) holds it; its time starts
/// again once that closes.
fn arm_idle(state: &mut State, tree: TreeId) {
    disarm_idle(state, tree);
    let mut held = false;
    let token = crate::timers::every(&state.handle, Duration::from_millis(IDLE_MS), move |state| {
        let open = state.bar(tree).filter(|b| b.tray_open).map(|b| b.output.clone());
        if let Some(output) = &open {
            let now_held = crate::autohideview::popup_on(state, output);
            let was_held = std::mem::replace(&mut held, now_held);
            if now_held {
                return TimeoutAction::ToDuration(Duration::from_millis(HELD_POLL_MS));
            }
            if was_held {
                return TimeoutAction::ToDuration(Duration::from_millis(IDLE_MS));
            }
        }
        state.bar_shared.reveal_idle.retain(|&(b, _)| b != tree);
        if open.is_some() {
            set(state, tree, false);
        }
        TimeoutAction::Drop
    });
    state.bar_shared.reveal_idle.push((tree, token));
}

/// An open run holds an auto-hidden bar shown, and only the pointer leaving its area would shut it.
pub fn keys_gone(state: &mut State, tree: TreeId) {
    let open = state.bar(tree).is_some_and(|b| b.tray_open);
    let on = state.bar_shared.tray_pointer == Some(tree);
    if state.config.taskbar.auto_hide && open && !on {
        arm_idle(state, tree);
    }
}

/// Whether `bar` must stay shown under auto-hide.
pub fn holds(bar: &Bar) -> bool {
    bar.tray_open || !bar.tray_reveal.settled(crate::animclock::now())
}

/// Redraws the bar of each moving run, and once more at its end. True while any still moves.
pub fn step(state: &mut State, now: Instant) -> bool {
    let due: Vec<TreeId> = (state.bars.iter())
        .filter(|b| !b.tray_reveal.settled(now) || b.tray_reveal_drawn != b.tray_reveal.x(now))
        .map(|b| b.tree)
        .collect();
    for t in due {
        state.redraw_taskbar(t);
    }
    // The arrow moves with its run, away from a pointer that has not.
    let trees: Vec<TreeId> = state.bars.iter().map(|b| b.tree).collect();
    for t in trees {
        relight(state, t);
    }
    let moving: Vec<Output> = (state.bars.iter())
        .filter(|b| !b.tray_reveal.settled(now))
        .map(|b| b.output.clone())
        .collect();
    if !moving.is_empty() {
        // A step that moves nothing a whole px still asks the next frame.
        crate::backend::schedule_on(state, &moving, crate::backend::Ask::Scene);
        return true;
    }
    // The last frame may have drawn the end already; auto-hide still has to hear of it.
    crate::autohideview::poke(state);
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn shape() -> TaskbarShape {
        TaskbarShape::CLASSIC
    }

    /// A run that opened to `x` over `SLIDE_MS` and has settled there.
    fn opened(x: i32, now: Instant) -> Tween {
        let then = now - Duration::from_millis(u64::from(SLIDE_MS));
        Tween::new(0.0, x.into(), then, SLIDE_MS, Ease::Out)
    }

    #[test]
    fn a_bottom_bar_draws_the_whole_cells_inside_the_run() {
        let s = shape();
        let one = reprisekit::taskbar::reveal_width(&s, 1);
        assert_eq!(cells(false, &s, 3, 0), 0);
        assert_eq!(cells(false, &s, 3, one - 1), 0);
        assert_eq!(cells(false, &s, 3, one), 1);
        assert_eq!(cells(false, &s, 3, 10 * one), 3);
    }

    #[test]
    fn a_side_bar_draws_every_hidden_cell_once_the_run_opens() {
        let s = shape();
        assert_eq!(cells(true, &s, 3, 0), 0);
        assert_eq!(cells(true, &s, 3, 1), 3);
    }

    #[test]
    fn an_open_run_shuts_at_once_when_nothing_is_hidden() {
        let now = Instant::now();
        let mut open = true;
        let mut slide = Tween::new(0.0, 60.0, now, SLIDE_MS, Ease::Out);
        assert!(!follow(&mut open, &mut slide, 0, now));
        assert!(!open);
        assert_eq!(slide.x(now), 0);
        assert!(slide.settled(now));
    }

    #[test]
    fn an_open_run_slides_on_to_a_wider_run_as_items_come() {
        let now = Instant::now();
        let mut open = true;
        let mut slide = opened(40, now);
        assert!(follow(&mut open, &mut slide, 60, now));
        assert!(open);
        assert_eq!(slide.x(now), 40, "the run moves on from where it is drawn");
        assert_eq!(slide.offset(now), -20, "the run heads for 60 px");
        let later = now + Duration::from_millis(u64::from(SLIDE_MS));
        assert_eq!(slide.x(later), 60);
    }

    #[test]
    fn a_run_past_its_width_settles_there_at_once() {
        let now = Instant::now();
        let mut open = true;
        let mut slide = opened(60, now);
        assert!(!follow(&mut open, &mut slide, 40, now), "items went");
        assert!(open);
        assert_eq!(slide.x(now), 40);
        assert!(slide.settled(now));
        let mut slide =
            Tween::new(0.0, 600.0, now - Duration::from_millis(50), SLIDE_MS, Ease::Out);
        assert!(slide.x(now) > 100);
        assert!(
            !follow(&mut open, &mut slide, 100, now),
            "a run opening past the bar's room stops at it"
        );
        assert_eq!(slide.x(now), 100);
    }

    #[test]
    fn a_settled_run_at_its_width_stays_put() {
        let now = Instant::now();
        let mut open = true;
        let mut slide = opened(60, now);
        assert!(!follow(&mut open, &mut slide, 60, now));
        assert_eq!(slide.x(now), 60);
    }

    #[test]
    fn a_shut_run_ignores_the_hidden_items() {
        let now = Instant::now();
        let mut open = false;
        let mut slide = Tween::at(0.0);
        assert!(!follow(&mut open, &mut slide, 60, now));
        assert!(!open);
        assert_eq!(slide.x(now), 0);
    }

    use crate::harness::{Harness, LEFT};
    use crate::tray::{TrayEvent, TrayItem};

    const KEY_ENTER: u32 = 28;

    fn passive(id: &str) -> TrayItem {
        TrayItem {
            id: id.into(),
            key: id.into(),
            service: id.into(),
            path: "/StatusNotifierItem".into(),
            title: id.into(),
            tooltip: String::new(),
            icon_name: None,
            icon_theme_path: None,
            pixmaps: Arc::from([]),
            named: Arc::from([]),
            menu_path: None,
            passive: true,
            pid: None,
            ..Default::default()
        }
    }

    /// A Classic bar on one output whose tray hides two passive items behind the arrow, and its
    /// tree.
    fn hidden_two() -> (Harness, TreeId) {
        let mut h = Harness::new();
        h.output("TEST-1", 1024, 768);
        let (events, _) = crate::tray::headless(&mut h.state);
        for id in ["a", "b"] {
            events.emit(TrayEvent::Added(passive(id)));
        }
        h.dispatch();
        assert_eq!(hidden(&h.state), 2, "both items wait behind the arrow");
        let tree = h.state.bars[0].tree;
        (h, tree)
    }

    /// The middle of bar `tree`'s arrow where it is drawn now.
    fn arrow(h: &Harness, tree: TreeId) -> (f64, f64) {
        let bar = h.state.bar(tree).expect("bar");
        let y = 768.0 - 15.0;
        let xs: Vec<f64> = (0..1024)
            .map(f64::from)
            .filter(|&x| h.state.bar_hit(bar, x, y) == TaskbarHit::Chevron)
            .collect();
        let (first, last) = (xs.first().expect("the arrow"), xs.last().expect("the arrow"));
        ((first + last) / 2.0, y)
    }

    fn open(h: &Harness, tree: TreeId) -> bool {
        h.state.bar(tree).is_some_and(|b| b.tray_open)
    }

    fn armed(h: &Harness, tree: TreeId) -> bool {
        h.state.bar_shared.reveal_idle.iter().any(|&(b, _)| b == tree)
    }

    fn look(h: &Harness, tree: TreeId) -> (bool, bool) {
        let b = h.state.bar(tree).expect("bar");
        (b.chevron_hot, b.chevron_held)
    }

    #[test]
    fn a_click_on_the_arrow_opens_the_run_and_a_second_shuts_it() {
        let (mut h, tree) = hidden_two();
        let (x, y) = arrow(&h, tree);
        h.click(x, y);
        assert!(open(&h, tree));
        h.run_for(u64::from(SLIDE_MS) + 50);
        let (x2, y) = arrow(&h, tree);
        assert!(x2 < x, "the run opened between the arrow and the shown icons");
        assert_eq!(look(&h, tree), (false, false), "the arrow slid from under the pointer");
        h.click(x2, y);
        assert!(!open(&h, tree));
    }

    #[test]
    fn an_opening_run_steps_on_its_bars_frames_on_the_animation_clock_until_it_settles() {
        let (mut h, tree) = hidden_two();
        // A minute off the wall clock, so a read of the wall clock shows.
        crate::animclock::hold_clock_at(Instant::now() + Duration::from_secs(60));
        let (x, y) = arrow(&h, tree);
        h.click(x, y);
        assert!(open(&h, tree));
        let drawn = |h: &Harness| h.state.bar(tree).expect("bar").tray_reveal_drawn;
        let full = h.state.bar(tree).expect("bar").layout.run_width;
        assert!(full > 0, "two hidden icons make a run");
        crate::backend::take_asks();
        crate::animclock::pass(u64::from(SLIDE_MS) / 2);
        crate::animclock::step(&mut h.state, crate::animclock::now());
        assert_eq!(crate::backend::take_asked_outputs(), ["TEST-1"], "a frame asks the next");
        assert!(
            0 < drawn(&h) && drawn(&h) < full,
            "the bar draws the run partway at half its time: {} of {full}",
            drawn(&h)
        );
        crate::animclock::pass(u64::from(SLIDE_MS) / 2);
        crate::animclock::step(&mut h.state, crate::animclock::now());
        assert!(!h.state.anim_clock.running(Anim::TrayReveal), "the run settles at its end");
        assert_eq!(drawn(&h), full, "the bar draws the whole run at its end");
        crate::backend::take_asks();
        crate::animclock::step(&mut h.state, crate::animclock::now());
        assert_eq!(crate::backend::take_asks(), [], "a frame after its end asks none");
    }

    #[test]
    fn under_reduce_motion_the_run_opens_and_shuts_at_once() {
        let (mut h, tree) = hidden_two();
        h.state.config.effects.reduce_motion = true;
        let (x, y) = arrow(&h, tree);
        h.click(x, y);
        assert!(open(&h, tree));
        let now = std::time::Instant::now();
        let reveal = |h: &Harness| h.state.bar(tree).expect("bar").tray_reveal;
        assert!(reveal(&h).settled(now), "no slide");
        let (x2, y) = arrow(&h, tree);
        assert!(x2 < x, "the run is open already");
        h.click(x2, y);
        assert!(!open(&h, tree));
        assert_eq!(reveal(&h).x(now), 0, "shut at once");
    }

    #[test]
    fn a_held_arrow_looks_held_only_while_the_pointer_is_on_it() {
        let (mut h, tree) = hidden_two();
        let (x, y) = arrow(&h, tree);
        h.pointer_to(x, y);
        h.button(LEFT, true);
        assert_eq!(look(&h, tree), (true, true), "held under the pointer");
        h.pointer_to(x, y - 200.0);
        assert_eq!(look(&h, tree), (false, false), "dragged off: at rest");
        h.pointer_to(x, y);
        assert_eq!(look(&h, tree), (true, true), "back on: held again");
        h.pointer_to(x, y - 200.0);
        h.button(LEFT, false);
        assert!(!open(&h, tree), "a release off the arrow opens nothing");
        h.click(x, y);
        h.button(LEFT, true);
        h.run_for(u64::from(SLIDE_MS) + 50);
        assert_eq!(look(&h, tree), (true, true), "held, it slides off under its own look");
    }

    #[test]
    fn a_second_button_ends_the_arrow_press_without_opening() {
        let (mut h, tree) = hidden_two();
        let (x, y) = arrow(&h, tree);
        h.pointer_to(x, y);
        h.button(LEFT, true);
        h.button(crate::input::BTN_RIGHT, true);
        assert!(!look(&h, tree).1, "no longer held");
        h.button(crate::input::BTN_RIGHT, false);
        h.button(LEFT, false);
        assert!(!open(&h, tree));
    }

    #[test]
    fn enter_on_the_arrow_of_an_auto_hidden_bar_toggles_its_run_and_keeps_the_keys() {
        let (mut h, tree) = hidden_two();
        let mut c = h.state.config.clone();
        c.taskbar.auto_hide = true;
        crate::configwatch::reload(&mut h.state, c);
        h.pointer_to(512.0, 300.0);
        h.run_for(crate::autohide::HIDE_DELAY.as_millis() as u64 + 400);
        let output = h.state.bars[0].output.clone();
        assert!(h.state.bar_hide.drawn(&output) > 0.0, "the bar hid");
        h.state.focus_bar_item(tree, TaskbarHit::Chevron);
        h.key(KEY_ENTER, true);
        h.key(KEY_ENTER, false);
        assert!(open(&h, tree));
        let keys = h.state.bar_shared.keys.expect("the bar keeps the keyboard");
        assert_eq!(keys.at, TaskbarHit::Chevron);
        assert!(!armed(&h, tree), "the keys hold it open");
        h.state.leave_bar_keys();
        assert!(armed(&h, tree), "without them its idle time runs");
        for (auto_hide, on) in [(false, None), (true, Some(tree))] {
            disarm_idle(&mut h.state, tree);
            h.state.config.taskbar.auto_hide = auto_hide;
            h.state.bar_shared.tray_pointer = on;
            keys_gone(&mut h.state, tree);
            assert!(!armed(&h, tree), "auto-hide {auto_hide}, the pointer on {on:?}: it stays");
        }
        h.state.focus_bar_item(tree, TaskbarHit::Chevron);
        h.key(KEY_ENTER, true);
        h.key(KEY_ENTER, false);
        assert!(!open(&h, tree));
    }

    #[test]
    fn leaving_the_open_runs_area_shuts_it_after_the_idle_time_and_coming_back_holds_it() {
        let (mut h, tree) = hidden_two();
        let (x, y) = arrow(&h, tree);
        h.click(x, y);
        assert!(open(&h, tree));
        h.pointer_to(x, y - 200.0);
        assert!(armed(&h, tree), "off the area: the idle timer runs");
        h.pointer_to(x, y);
        assert!(!armed(&h, tree), "back on the area: it stops");
        h.run_for(IDLE_MS + 100);
        assert!(open(&h, tree), "the pointer on the area holds the run");
        h.pointer_to(x, y - 200.0);
        h.run_for(IDLE_MS + 100);
        assert!(!open(&h, tree), "the idle time shut it");
        assert!(!armed(&h, tree));
    }

    #[test]
    fn a_menu_holds_an_open_run_and_its_whole_idle_time_starts_again_once_it_closes() {
        let (mut h, tree) = hidden_two();
        let (x, y) = arrow(&h, tree);
        h.click(x, y);
        h.pointer_to(x, y - 200.0);
        h.state.open_taskbar_menu((512, 760), None);
        h.run_for(IDLE_MS + 2 * HELD_POLL_MS);
        assert!(open(&h, tree));
        h.state.close_menu();
        h.run_for(IDLE_MS - 100);
        assert!(open(&h, tree));
        h.run_for(HELD_POLL_MS + 200);
        assert!(!open(&h, tree));
    }
}
