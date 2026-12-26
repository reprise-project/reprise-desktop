//! The display switcher on the scene: `reprisekit::controls::projector`'s four tiles centred on the
//! output under the pointer, on the menu layer, opened by the `display-switcher` bind with the
//! current choice lit. Each further press of the bind moves on; letting go of its modifiers after
//! a move, Enter or a click picks (`State::project`). Opened and let go without a move, it stays
//! for the arrows. Escape, a press elsewhere, the lock and a reload close it.

use crate::dialogview::panel_key;
use reprisekit::controls::projector::{self, Event, Projector, ProjectorLayout};
use reprisekit::interfaces;
use reprisekit::keys::Key;
use reprisekit::tr;
use reprisescene::{BufferId, TreeId};
use smithay::output::Output;

use crate::compositor::{SceneOwner, State};
use crate::glass::{self, Backdrop};
use crate::input::BTN_LEFT;
use crate::keys;
use crate::output::upload_scaled;
use crate::raster::Rect;

#[derive(Default)]
pub struct ProjectorView {
    shown: Option<Shown>,
}

struct Shown {
    output: Output,
    model: Projector,
    /// Logical.
    layout: ProjectorLayout,
    at: (i32, i32),
    /// The bind's modifiers while still held from the press that opened it; 0 once let go.
    mods: u32,
    /// A press of the bind moved the lit tile since it opened.
    moved: bool,
    /// In `layers.menu`, tagged `SceneOwner::Projector`: the glass tree, then the buffer.
    tree: TreeId,
    glass_tree: TreeId,
    glass: Backdrop,
    buffer: BufferId,
}

impl ProjectorView {
    pub fn is_open(&self) -> bool {
        self.shown.is_some()
    }
}

fn place(area: Rect, size: (i32, i32)) -> (i32, i32) {
    (area.x + (area.width - size.0) / 2, area.y + (area.height - size.1) / 2)
}

/// `mods` are the bind's modifiers. Opens the switcher, or moves to the next choice while open.
pub fn bind(state: &mut State, mods: u32) {
    if let Some(s) = state.projector.shown.as_mut() {
        s.moved = true;
        let e = s.model.key(Key::Right);
        return act(state, e);
    }
    open(state, mods);
}

fn open(state: &mut State, mods: u32) {
    if state.desktop_locked() {
        return;
    }
    state.cancel_interaction();
    state.close_menu();
    crate::snappickerview::hide(state);
    let Some(output) = state.pointer_output().or_else(|| state.console_primary()) else {
        return;
    };
    let (now, connected) = state.projection();
    let model = Projector::new(now, connected);
    let layout = ProjectorLayout::compute(state.config.theme.text);
    let at = place(state.usable_area(Some(&output)), (layout.width, layout.height));
    let scene = &mut state.scene;
    let tree = scene.tree_create(state.layers.menu);
    scene.set_data(tree, Some(SceneOwner::Projector));
    crate::glass::leave_out(scene, tree);
    crate::output::keep_on(scene, tree, &output);
    scene.set_position(tree, at.0, at.1);
    let glass_tree = scene.tree_create(tree);
    let buffer = scene.buffer_create(tree);
    state.projector.shown = Some(Shown {
        output,
        model,
        layout,
        at,
        mods,
        moved: false,
        tree,
        glass_tree,
        glass: Backdrop::new(),
        buffer,
    });
    redraw(state);
}

/// The monitors changed: offers what they can show now, centred on its output again.
pub(crate) fn refit(state: &mut State) {
    if !state.projector.is_open() {
        return;
    }
    let (now, connected) = state.projection();
    let fresh = Projector::new(now, connected);
    let Some(area) = open_on(state).map(|o| state.usable_area(Some(&o))) else {
        return;
    };
    let Some(s) = state.projector.shown.as_mut() else {
        return;
    };
    s.model.enabled = fresh.enabled;
    if !fresh.enabled[s.model.lit] {
        s.model.lit = fresh.lit;
    }
    s.at = place(area, (s.layout.width, s.layout.height));
    state.scene.set_position(s.tree, s.at.0, s.at.1);
    redraw(state);
}

pub fn hide(state: &mut State) {
    let Some(s) = state.projector.shown.take() else {
        return;
    };
    state.destroy_redrawn(s.tree);
    crate::access::touch(state);
}

pub fn open_on(state: &State) -> Option<Output> {
    Some(state.projector.shown.as_ref()?.output.clone())
}

pub(crate) fn redraw(state: &mut State) {
    let Some(s) = state.projector.shown.as_ref() else {
        return;
    };
    let tree = s.tree;
    let was = state.scene.outputs_of(tree);
    let target = state.target_at(Some(&s.output));
    let scale = target.scale();
    let theme = state.config.theme.scaled(scale);
    let size = (s.layout.width, s.layout.height);
    let pane =
        glass::wanted(&state.config).then(|| glass::sheet_pane(size, projector::PANEL_CORNER));
    let canvas = interfaces::draw_projector(
        &theme,
        &s.layout.scaled(scale),
        state.text.for_target(target),
        &s.model,
    );
    let Some(s) = state.projector.shown.as_mut() else {
        return;
    };
    let scene = &mut state.scene;
    upload_scaled(scene, s.buffer, &canvas, scale);
    s.glass.set(scene, &state.glass, s.glass_tree, pane);
    state.redraw_nodes(was, &[tree.into()]);
    crate::access::touch(state);
}

/// At a layout point, while the switcher is open there.
pub fn hit(state: &State, lx: f64, ly: f64) -> Option<usize> {
    let s = state.projector.shown.as_ref()?;
    let x = (lx - f64::from(s.at.0)).floor() as i32;
    let y = (ly - f64::from(s.at.1)).floor() as i32;
    s.layout.hit(x, y)
}

pub fn hover(state: &mut State, tile: Option<usize>) {
    let e = state.projector.shown.as_mut().map(|s| s.model.hover(tile));
    if let Some(e) = e {
        act(state, e);
    }
}

pub fn light(state: &mut State, tile: usize) {
    let e = state.projector.shown.as_mut().map(|s| s.model.light(tile));
    if let Some(e) = e {
        act(state, e);
    }
}

pub fn press(state: &mut State, tile: Option<usize>, button: u32) {
    if button != BTN_LEFT {
        return;
    }
    let e = state.projector.shown.as_ref().map(|s| s.model.click(tile));
    if let Some(e) = e {
        act(state, e);
    }
}

/// By its first keysym (`KeyRoute::Projector`).
pub fn key(state: &mut State, sym: u32) {
    let Some(key) = panel_key(sym, 0) else {
        return;
    };
    let e = state.projector.shown.as_mut().map(|s| s.model.key(key));
    if let Some(e) = e {
        act(state, e);
    }
}

/// After every key: once the bind's modifiers are let go, a switcher moved since it opened picks
/// the lit choice; one never moved stays open for the arrows and Enter.
pub fn modifiers(state: &mut State) {
    let Some(s) = state.projector.shown.as_ref() else {
        return;
    };
    if s.mods == 0 {
        return;
    }
    let held = keys::mask(&state.keyboard().modifier_state());
    if held & s.mods != 0 {
        return;
    }
    if s.moved {
        let e = Event::Pick(s.model.choice());
        act(state, e);
    } else if let Some(s) = state.projector.shown.as_mut() {
        s.mods = 0;
    }
}

fn act(state: &mut State, e: Event) {
    match e {
        Event::None => {}
        Event::Redraw => redraw(state),
        Event::Close => hide(state),
        Event::Pick(p) => {
            hide(state);
            state.project(p);
        }
    }
}

pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let s = state.projector.shown.as_ref()?;
    let rect = Rect::new(s.at.0, s.at.1, s.layout.width, s.layout.height);
    let mut tree = crate::access::root(Role::Window, &tr!("desk-display-switcher-window"), rect);
    let focus = projector::access(&s.layout, &s.model, &mut tree, ROOT);
    tree.set_focus(focus);
    Some(tree)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Harness;
    use reprisekit::projection::Projection;

    fn lit(h: &Harness) -> Projection {
        h.state.projector.shown.as_ref().unwrap().model.choice()
    }

    #[test]
    fn the_bind_opens_on_what_shows_and_each_press_moves_on() {
        let mut h = Harness::new();
        h.head("DP-1", 1920, 1080);
        h.head("DP-2", 1920, 1080);
        bind(&mut h.state, keys::MOD_LOGO);
        assert!(h.state.projector.is_open());
        assert_eq!(lit(&h), Projection::Extend);
        bind(&mut h.state, keys::MOD_LOGO);
        assert_eq!(lit(&h), Projection::Duplicate);
        key(&mut h.state, keys::KEY_Escape);
        assert!(!h.state.projector.is_open(), "Escape keeps what runs");
        assert_eq!(h.state.projection().0, Projection::Extend);
    }

    #[test]
    fn a_monitor_plugged_in_or_out_changes_what_the_open_switcher_offers() {
        let mut h = Harness::new();
        let one = h.head("DP-1", 1920, 1080);
        bind(&mut h.state, keys::MOD_LOGO);
        let offered = |h: &Harness| h.state.projector.shown.as_ref().unwrap().model.enabled;
        assert_ne!(offered(&h), [true; 4]);
        let was = lit(&h);
        let two = h.head("DP-2", 1920, 1080);
        crate::outputmgmt::publish(&mut h.state);
        assert_eq!(offered(&h), [true; 4]);
        assert_eq!(lit(&h), was, "the lit choice is still there");
        hide(&mut h.state);
        h.pointer_to(1920.0 + 960.0, 540.0);
        bind(&mut h.state, keys::MOD_LOGO);
        assert_eq!(open_on(&h.state), Some(two.clone()));
        h.state.test_heads.retain(|o| *o != one);
        h.unplug(&one);
        let s = h.state.projector.shown.as_ref().expect("still open on DP-2");
        assert_ne!(s.model.enabled, [true; 4]);
        let b = h.state.layout_box(Some(&two));
        assert!(b.contains(s.at.0, s.at.1), "{:?} lies on DP-2 at {b:?}", s.at);
    }

    #[test]
    fn letting_go_without_a_move_keeps_it_open_and_enter_picks() {
        let mut h = Harness::new();
        h.head("DP-1", 1920, 1080);
        h.head("DP-2", 1920, 1080);
        bind(&mut h.state, keys::MOD_LOGO);
        modifiers(&mut h.state);
        assert!(h.state.projector.is_open(), "no move: it stays");
        key(&mut h.state, keys::KEY_Right);
        key(&mut h.state, keys::KEY_Return);
        h.dispatch();
        assert!(!h.state.projector.is_open());
        assert_eq!(h.state.projection().0, Projection::Duplicate);
    }

    #[test]
    fn letting_go_after_a_move_picks_the_lit_choice() {
        let mut h = Harness::new();
        h.head("DP-1", 1920, 1080);
        h.head("DP-2", 1920, 1080);
        bind(&mut h.state, keys::MOD_LOGO);
        bind(&mut h.state, keys::MOD_LOGO);
        bind(&mut h.state, keys::MOD_LOGO);
        assert_eq!(lit(&h), Projection::Only(0));
        modifiers(&mut h.state);
        h.dispatch();
        assert!(!h.state.projector.is_open());
        assert_eq!(h.state.projection(), (Projection::Only(0), 2));
    }

    #[test]
    fn a_pick_reaches_no_window_under_the_switcher() {
        let mut h = Harness::new();
        h.head("DP-1", 1920, 1080);
        h.head("DP-2", 1280, 720);
        let (mut c, a) = h.client("a", 1000, 600);
        h.state.move_to(a.id, 1920 + 140, 60);
        h.pointer_to(1920.0 + 640.0, 360.0);
        bind(&mut h.state, keys::MOD_LOGO);
        let s = h.state.projector.shown.as_ref().expect("the switcher opens");
        let i = (Projection::ALL.iter())
            .position(|&p| p == Projection::Duplicate)
            .expect("a Duplicate tile");
        let r = s.layout.tiles[i];
        let (x, y) = (s.at.0 + r.x + r.width / 2, s.at.1 + r.y + r.height / 2);
        h.pointer_to(f64::from(x), f64::from(y));
        h.roundtrip(&mut c);
        c.side.buttons.clear();
        h.button(BTN_LEFT, true);
        assert!(!h.state.projector.is_open(), "the press picks and closes");
        assert_eq!(h.state.projection().0, Projection::Duplicate);
        let under = h.state.scene_hit(h.state.pointer_location());
        assert!(
            matches!(under, crate::input::Hit::Surface { window: Some(w), .. } if w == a.id),
            "a lies under the pointer once the switcher is gone: {under:?}"
        );
        h.button(BTN_LEFT, false);
        h.roundtrip(&mut c);
        assert_eq!(c.side.buttons, []);
        let pointer = h.state.pointer();
        assert!(!pointer.is_grabbed());
    }
}
