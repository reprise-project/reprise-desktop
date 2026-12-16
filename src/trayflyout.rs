//! The hidden icons' flyout on the scene graph: a `reprisekit::trayflyout` panel on the menu layer, opened from the
//! taskbar's ^ cell, listing the tray items whose status is Passive. Opened from the bar's keys it
//! holds the keyboard (`key`) until it closes.

use crate::barplace::BarPlacement;
use crate::compositor::{SceneOwner, State};
use crate::glass::{self, Backdrop};
use crate::input::{BTN_LEFT, BTN_RIGHT};
use crate::keys::MOD_SHIFT;
use crate::output::upload_scaled;
use crate::popupfade::PopupKey;
use crate::raster::Rect;
use reprisekit::icon::ICON_SIZE;
use reprisekit::taskbar::Edge;
use reprisekit::tr;
use reprisekit::trayflyout::{self, FlyoutKey, FlyoutLayout};
use reprisescene::{BufferId, TreeId};
use smithay::output::Output;
use std::sync::Arc;

pub struct FlyoutView {
    /// In `layers.menu`, tagged `SceneOwner::TrayFlyout`: the glass tree,
    /// then the buffer.
    tree: TreeId,
    glass_tree: TreeId,
    /// The glass under the frame; empty unless the look has glass drawn
    /// translucent.
    glass: Backdrop,
    buffer: BufferId,
    output: Output,
    layout: FlyoutLayout,
    at: (i32, i32),
    ids: Vec<String>,
    wheel: Option<(usize, bool, reprisekit::pointer::WheelCarry)>,
    link_hot: bool,
    /// The stop with the keyboard (`FlyoutLayout::key`) while the flyout holds it.
    keys: Option<usize>,
    #[cfg(test)]
    pub draws: usize,
}

/// Where a flyout `size` big goes from the ^ `cell` (layout coordinates)
/// on bar `p`: centred on it along the bar, on the screen side of the
/// bar, clamped inside `usable`.
pub fn place(cell: Rect, size: (i32, i32), p: &BarPlacement, usable: Rect) -> (i32, i32) {
    let (w, h) = size;
    let anchor = if p.edge.is_side() {
        Rect::new(cell.x, cell.y + cell.height / 2 - h / 2, cell.width, h)
    } else {
        Rect::new(cell.x + cell.width / 2 - w / 2, cell.y, w, cell.height)
    };
    crate::barplace::bar_popup(p, anchor, (w, h), usable)
}

fn view(state: &mut State) -> Option<&mut FlyoutView> {
    state.tray.as_mut()?.flyout.as_mut()
}

pub fn open_on(state: &State) -> Option<Output> {
    Some(state.tray.as_ref()?.flyout.as_ref()?.output.clone())
}

/// Whether the open flyout holds the keyboard.
pub fn has_keys(state: &State) -> bool {
    (state.tray.as_ref()).is_some_and(|t| t.flyout.as_ref().is_some_and(|v| v.keys.is_some()))
}

/// The open flyout takes the keyboard on its first stop: Enter on the ^ opened it.
pub(crate) fn take_keys(state: &mut State) {
    let Some(v) = view(state) else { return };
    if v.keys.is_none() {
        v.keys = Some(0);
        redraw(state);
    }
}

/// A press for the flyout with the keyboard: its first keysym and the modifiers held. Escape
/// closes it, handing the keys back to the bar; Enter and the Menu key click the stop.
pub fn key(state: &mut State, sym: u32, mods: u32) {
    let Some(v) = view(state) else { return };
    let Some(at) = v.keys else { return };
    match v.layout.key(at, sym, mods & MOD_SHIFT != 0) {
        None => {}
        Some(FlyoutKey::Close) => close(state),
        Some(FlyoutKey::Focus(to)) => {
            if to != at {
                v.keys = Some(to);
                redraw(state);
            }
        }
        Some(k @ (FlyoutKey::Activate | FlyoutKey::Menu)) => {
            let button = if k == FlyoutKey::Activate {
                BTN_LEFT
            } else {
                BTN_RIGHT
            };
            let (output, link) = (v.output.clone(), at == v.ids.len());
            let menus_were = state.menus.len();
            crate::autohideview::tray_pressed(state, &output);
            if !link {
                activate(state, Some(at), button);
            } else if button == BTN_LEFT {
                crate::tray::customize(state);
            }
            if menus_were == 0 && !state.menus.is_empty() {
                state.enter_menu_keys();
            }
        }
    }
}

/// A press on bar `bar`'s ^ cell: a left click opens the flyout unless it
/// was open from this same ^ before the press (`was_on`, its output then),
/// which closed it. Open on another output, the press moves it here.
pub fn chevron_press(state: &mut State, bar: TreeId, button: u32, was_on: Option<Output>) {
    let Some(output) = state.bar(bar).map(|b| b.output.clone()) else {
        return;
    };
    if button == BTN_LEFT && was_on.as_ref() != Some(&output) {
        open(state, output);
    }
}

fn open(state: &mut State, output: Output) {
    close(state);
    if !crate::tray::chevron_shown(state) {
        return;
    }
    let bar = bar_on(state, &output);
    let scene = &mut state.scene;
    let tree = scene.tree_create(state.layers.menu);
    scene.set_data(tree, Some(SceneOwner::TrayFlyout));
    crate::glass::leave_out(scene, tree);
    crate::output::keep_on(scene, tree, &output);
    let glass_tree = scene.tree_create(tree);
    let buffer = scene.buffer_create(tree);
    let v = FlyoutView {
        tree,
        glass_tree,
        glass: Backdrop::new(&state.glass),
        buffer,
        output: output.clone(),
        layout: FlyoutLayout::compute(&state.config.theme, 0),
        at: (0, 0),
        ids: Vec::new(),
        wheel: None,
        link_hot: false,
        keys: None,
        #[cfg(test)]
        draws: 0,
    };
    let Some(tray) = state.tray.as_mut() else {
        state.scene.destroy(tree);
        return;
    };
    tray.flyout = Some(v);
    let from = crate::popupfade::reclaim(state, &PopupKey::TrayFlyout(output.clone()));
    if crate::popupfade::fades(state) {
        crate::popupfade::arrive(state, tree, output, from.unwrap_or(0.0));
    }
    // The ^ draws pressed while the flyout is open; its bar's redraw
    // lists the items (`bar_redrawn`).
    match bar {
        Some(bar) => state.redraw_taskbar(bar),
        None => refresh(state),
    }
}

fn bar_on(state: &State, output: &Output) -> Option<TreeId> {
    state
        .bars
        .iter()
        .find(|b| b.output == *output)
        .map(|b| b.tree)
}

pub fn close(state: &mut State) {
    let Some(v) = state.tray.as_mut().and_then(|t| t.flyout.take()) else {
        return;
    };
    let key = PopupKey::TrayFlyout(v.output.clone());
    crate::popupfade::leave(state, v.tree, key, Some((v.glass, v.glass_tree)));
    if let Some(bar) = bar_on(state, &v.output) {
        state.redraw_taskbar(bar);
    }
    crate::access::touch(state);
    crate::autohideview::poke(state);
}

/// Bars were drawn again (`output`'s, or every one for None): the ^ may
/// have moved or gone, the hidden items, the look or the scale changed.
/// When the open flyout is on such a bar, list the items again from the
/// ^ as now drawn, or close when there is no ^ any more.
pub fn bar_redrawn(state: &mut State, output: Option<&Output>) {
    let Some(on) = open_on(state) else { return };
    if output.is_none_or(|o| *o == on) {
        refresh(state);
    }
}

/// List the items again from the ^ cell as it is now drawn, or close
/// when there is no ^ cell any more.
fn refresh(state: &mut State) {
    let Some(output) = open_on(state) else {
        return;
    };
    let chevron = state
        .bars
        .iter()
        .find(|b| b.output == output)
        .and_then(|b| b.layout.chevron);
    let (true, Some(cell)) = (crate::tray::chevron_shown(state), chevron) else {
        close(state);
        return;
    };
    let ids: Vec<String> = state
        .tray
        .as_ref()
        .map(|t| t.hidden.iter().map(|i| i.id.clone()).collect())
        .unwrap_or_default();
    let layout = FlyoutLayout::compute(&state.config.theme, ids.len());
    let p = state.bar_placement(&output);
    let cell = crate::tray::bar_cell(p.shown, cell);
    let usable = state.usable_area(Some(&output));
    let at = place(cell, (layout.width, layout.height), &p, usable);
    let Some(v) = view(state) else { return };
    // The keyboard stays on the same item, or on the link one past the icons.
    let last = layout.stops().saturating_sub(1);
    v.keys = v.keys.map(|k| {
        let to = match v.ids.get(k) {
            Some(id) => ids.iter().position(|i| i == id),
            None => Some(ids.len()),
        };
        to.unwrap_or(k).min(last)
    });
    v.layout = layout;
    v.at = at;
    v.ids = ids;
    redraw(state);
}

/// The open flyout's tree: a button per hidden item, named by its
/// tooltip, else its title.
pub fn access(state: &State) -> Option<reprisekit::access::Tree> {
    use reprisekit::access::{ROOT, accesskit::Role};
    let tray = state.tray.as_ref()?;
    let v = tray.flyout.as_ref()?;
    let rect = Rect::new(v.at.0, v.at.1, v.layout.width, v.layout.height);
    let mut tree = crate::access::root(Role::Window, &tr!("bar-flyout-name"), rect);
    let names: Vec<String> = tray
        .hidden
        .iter()
        .map(crate::tray::TrayItem::name)
        .collect();
    trayflyout::access(&v.layout, &names, v.keys, &mut tree, ROOT);
    Some(tree)
}

/// Theme icons landed while the open flyout showed a stand-in: it draws again.
pub(crate) fn icons_landed(state: &mut State) {
    redraw(state);
}

/// Draws the open flyout again; nothing when it is closed.
pub(crate) fn redraw(state: &mut State) {
    let waits = state.icons.waits();
    paint(state);
    state.note_icon_waits(waits, crate::icon::IconWaiter::TrayFlyout);
}

fn paint(state: &mut State) {
    let Some(output) = open_on(state) else { return };
    let target = state.target_at(Some(&output));
    let scale = target.scale();
    let items: Vec<crate::tray::TrayItem> = state
        .tray
        .as_ref()
        .map(|t| t.hidden.clone())
        .unwrap_or_default();
    let px = ICON_SIZE * scale;
    let icons: Vec<_> = items
        .iter()
        .map(|it| crate::tray::item_icon(state, it, px).map(Arc::unwrap_or_clone))
        .collect();
    let theme = state.config.theme.scaled(scale);
    let Some(size) = view(state).map(|v| (v.layout.width, v.layout.height)) else {
        return;
    };
    let pane = glass::flyout_glass(&state.config, size);
    let Some(tray) = state.tray.as_mut() else {
        return;
    };
    let Some(v) = tray.flyout.as_mut() else {
        return;
    };
    #[cfg(test)]
    {
        v.draws += 1;
    }
    let canvas = trayflyout::draw(
        &theme,
        state.text.for_target(target),
        &v.layout.scaled(scale),
        &icons,
        v.link_hot,
        v.keys,
    );
    let scene = &mut state.scene;
    let tree = v.tree;
    let was = scene.outputs_of(tree);
    upload_scaled(scene, v.buffer, &canvas, scale);
    glass::place_flyout(scene, v.buffer, &state.config.theme, size);
    scene.set_position(tree, v.at.0, v.at.1);
    v.glass.set(scene, &state.glass, v.glass_tree, pane);
    state.redraw_nodes(was, &[tree.into()]);
    crate::access::touch(state);
}

pub fn hit(state: &State, lx: f64, ly: f64) -> Option<usize> {
    let v = state.tray.as_ref()?.flyout.as_ref()?;
    let x = (lx - f64::from(v.at.0)).floor() as i32;
    let y = (ly - f64::from(v.at.1)).floor() as i32;
    v.layout.hit(x, y)
}

/// The pointer moved, onto flyout cell `cell` (`None`: off the flyout or
/// between its cells): the Customize... link, one past the icons, draws
/// underlined while the pointer rests on it.
pub fn hover(state: &mut State, cell: Option<usize>) {
    let Some(v) = view(state) else { return };
    let hot = v.layout.link.is_some() && cell == Some(v.ids.len());
    if std::mem::replace(&mut v.link_hot, hot) != hot {
        redraw(state);
    }
}

/// A press on the flyout: a left press on an icon holds it for `tray::drag`, which activates it
/// on the release; any other button on an icon acts at once; on the panel around the icons it
/// does nothing.
pub fn press(state: &mut State, cell: Option<usize>, button: u32) {
    let Some(v) = view(state) else { return };
    if cell == Some(v.ids.len()) && v.layout.link.is_some() {
        if button == BTN_LEFT {
            crate::tray::customize(state);
        }
        return;
    }
    let output = v.output.clone();
    let held = (button == BTN_LEFT)
        .then(|| cell.and_then(|i| v.ids.get(i)).cloned())
        .flatten();
    match (held, bar_on(state, &output)) {
        (Some(id), Some(bar)) => {
            crate::notifycenter::close(state);
            crate::tray::drag::press(state, bar, id, crate::tray::drag::Source::Flyout);
        }
        _ => activate(state, cell, button),
    }
}

/// The left button let go of flyout item `id` without dragging it: it activates if the pointer
/// is still on its cell.
pub fn release(state: &mut State, id: &str) {
    let p = state.pointer_location();
    let Some(v) = state.tray.as_ref().and_then(|t| t.flyout.as_ref()) else {
        return;
    };
    let (cell, output) = (v.ids.iter().position(|i| i == id), v.output.clone());
    if cell.is_some() && hit(state, p.x, p.y) == cell {
        crate::autohideview::tray_pressed(state, &output);
        activate(state, cell, BTN_LEFT);
    }
}

/// A click on flyout cell `cell`: on an icon it closes the flyout and goes to the item as a
/// click on its bar icon would.
fn activate(state: &mut State, cell: Option<usize>, button: u32) {
    let Some(v) = view(state) else { return };
    let Some((id, r)) = cell.and_then(|i| Some((v.ids.get(i)?.clone(), *v.layout.cells.get(i)?)))
    else {
        return;
    };
    let output = v.output.clone();
    let cell = Rect::new(v.at.0 + r.x, v.at.1 + r.y, r.width, r.height);
    let icon = Rect::new(
        cell.x + (r.width - ICON_SIZE) / 2,
        cell.y + (r.height - ICON_SIZE) / 2,
        ICON_SIZE,
        ICON_SIZE,
    );
    let at = click_point(cell, state.bar_placement(&output).edge);
    close(state);
    crate::notifycenter::close(state);
    crate::tray::click_item(state, output, id, icon, at, button);
}

/// The middle of open flyout cell `i`, in layout coordinates.
#[cfg(test)]
pub fn cell_middle(state: &State, i: usize) -> Option<(f64, f64)> {
    let v = state.tray.as_ref()?.flyout.as_ref()?;
    let r = v.layout.cells.get(i)?;
    let x = v.at.0 + r.x + r.width / 2;
    let y = v.at.1 + r.y + r.height / 2;
    Some((f64::from(x), f64::from(y)))
}

/// Where a click on flyout cell `cell` (layout coordinates) reaches its
/// item: on the cell's edge facing the screen, level with its middle, as a
/// click on the bar reaches it on the bar's.
fn click_point(cell: Rect, edge: Edge) -> (i32, i32) {
    let (cx, cy) = (cell.x + cell.width / 2, cell.y + cell.height / 2);
    match edge {
        Edge::Bottom => (cx, cell.y),
        Edge::Top => (cx, cell.bottom()),
        Edge::Left => (cell.right(), cy),
        Edge::Right => (cell.x, cy),
    }
}

/// A wheel event over `cell`: whole notches go to its item, the sub-notch
/// remainder stays for the next event over the same cell and axis.
pub fn scroll(state: &mut State, cell: usize, horizontal: bool, discrete: i32, continuous: f64) {
    let Some(v) = view(state) else { return };
    let mut carry = match v.wheel {
        Some((c, h, carry)) if c == cell && h == horizontal => carry,
        _ => Default::default(),
    };
    let steps = -carry.notches(discrete, continuous);
    v.wheel = Some((cell, horizontal, carry));
    let Some(id) = v.ids.get(cell).cloned() else {
        return;
    };
    crate::tray::scroll_item(state, id, steps, horizontal);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flyout_click_reaches_the_item_on_the_cells_screen_side_edge() {
        let cell = Rect::new(1700, 990, 24, 24);
        assert_eq!(click_point(cell, Edge::Bottom), (1712, 990), "its top");
        assert_eq!(click_point(cell, Edge::Top), (1712, 1014), "its foot");
        assert_eq!(
            click_point(cell, Edge::Left),
            (1724, 1002),
            "its right side"
        );
        assert_eq!(
            click_point(cell, Edge::Right),
            (1700, 1002),
            "its left side"
        );
    }

    #[test]
    fn the_flyout_sits_centred_on_the_screen_side_of_the_chevron() {
        use crate::barplace;
        let screen = Rect::new(0, 0, 1920, 1080);
        let bottom = barplace::place(screen, Edge::Bottom, 40);
        let usable = barplace::usable(screen, &bottom);
        let cell = Rect::new(1700, 1052, 16, 16);
        assert_eq!(place(cell, (104, 56), &bottom, usable), (1656, 984));
        let cell = Rect::new(1900, 1052, 16, 16);
        assert_eq!(place(cell, (104, 56), &bottom, usable), (1816, 984));
        assert_eq!(place(cell, (104, 2000), &bottom, usable).1, 0);
        let top = barplace::place(screen, Edge::Top, 40);
        let usable = barplace::usable(screen, &top);
        let cell = Rect::new(1700, 12, 16, 16);
        assert_eq!(place(cell, (104, 56), &top, usable), (1656, 40));
        // Beside a left bar it stands off the bar's right edge, centred
        // down the ^.
        let left = barplace::place(screen, Edge::Left, 60);
        let usable = barplace::usable(screen, &left);
        let cell = Rect::new(2, 900, 16, 16);
        assert_eq!(place(cell, (104, 56), &left, usable), (60, 880));
    }

    /// Fills `h`'s tray with five passive items, so the ^ shows; the returned ends keep it.
    fn passive_items(
        h: &mut crate::harness::Harness,
    ) -> (
        std::sync::mpsc::Sender<crate::tray::TrayEvent>,
        std::os::fd::OwnedFd,
        async_channel::Receiver<crate::tray::TrayCommand>,
    ) {
        use crate::tray::{TrayEvent, TrayItem};
        use std::os::fd::AsRawFd;
        let (tx, wake, heard) = crate::tray::headless(&mut h.state);
        for id in ["a", "b", "c", "d", "e"] {
            let item = TrayItem {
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
            };
            tx.send(TrayEvent::Added(item)).expect("send");
        }
        // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
        let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
        assert_eq!(wrote, 8);
        h.dispatch();
        (tx, wake, heard)
    }

    #[test]
    fn the_flyout_fades_in_and_closed_fades_out_from_where_it_got() {
        let mut h = crate::harness::Harness::new();
        let out = h.output("TEST-1", 1024, 768);
        let _tray = passive_items(&mut h);
        let t0 = std::time::Instant::now() + std::time::Duration::from_secs(60);
        crate::animclock::hold_clock_at(t0);
        open(&mut h.state, out.clone());
        let tree = view(&mut h.state).expect("the flyout is open").tree;
        assert_eq!(h.state.scene.opacity(tree), Some(0.0), "it starts unseen");
        let t = t0 + std::time::Duration::from_millis(75);
        crate::animclock::step(&mut h.state, t);
        let half = h.state.scene.opacity(tree).unwrap();
        assert!((half - 0.5).abs() < 0.02, "half way in: {half}");
        close(&mut h.state);
        assert_eq!(h.state.popup_fades.leaving(), [tree]);
        open(&mut h.state, out);
        let again = view(&mut h.state).expect("the flyout is open again").tree;
        assert_eq!(
            h.state.scene.opacity(tree),
            None,
            "the fading flyout gave way"
        );
        let at = h.state.scene.opacity(again).unwrap();
        assert!((at - half).abs() < 0.02, "it goes on from {half}, got {at}");
        crate::animclock::step(&mut h.state, t + std::time::Duration::from_secs(1));
        assert_eq!(h.state.scene.opacity(again), Some(1.0));
    }

    #[test]
    fn the_keyboard_keeps_its_stop_when_the_hidden_items_change() {
        use crate::tray::{TrayEvent, TrayItem};
        use std::os::fd::AsRawFd;
        let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        let out = h.output("TEST-1", 1024, 768);
        let (tx, wake, _heard) = passive_items(&mut h);
        open(&mut h.state, out);
        take_keys(&mut h.state);
        let send = |h: &mut crate::harness::Harness, e: TrayEvent| {
            tx.send(e).expect("send");
            // SAFETY: `wake` is an open eventfd and the buffer a live 8-byte local.
            let wrote = unsafe { libc::write(wake.as_raw_fd(), (&1u64 as *const u64).cast(), 8) };
            assert_eq!(wrote, 8);
            h.dispatch();
        };
        let v = view(&mut h.state).expect("the flyout is open");
        assert!(v.layout.link.is_some(), "Glass draws the Customize... link");
        v.keys = Some(v.ids.len());
        let item = TrayItem {
            id: "f".into(),
            key: "f".into(),
            service: "f".into(),
            path: "/StatusNotifierItem".into(),
            title: "f".into(),
            passive: true,
            ..Default::default()
        };
        send(&mut h, TrayEvent::Added(item));
        let v = view(&mut h.state).expect("the flyout is open");
        assert_eq!(v.ids.len(), 6, "the new passive item is listed");
        assert_eq!(v.keys, Some(6), "the keyboard stays on the link");
        v.keys = v.ids.iter().position(|i| i == "c");
        let first = v.ids[0].clone();
        assert_ne!(first, "c");
        send(&mut h, TrayEvent::Removed(first));
        let v = view(&mut h.state).expect("the flyout is open");
        assert_eq!(v.ids.len(), 5, "the removed item is gone");
        let on = v.keys.map(|k| v.ids[k].as_str());
        assert_eq!(on, Some("c"), "the keyboard stays on c");
    }

    #[test]
    fn a_flyout_at_the_outputs_bottom_edge_keeps_its_shadow_off_the_output_below() {
        let config = crate::config::Config::parse("[appearance]\ninterface = \"glass\"\n").unwrap();
        let mut h = crate::harness::Harness::with_config(config);
        let top = h.output("TEST-1", 1024, 768);
        let below = h.output("TEST-2", 1024, 768);
        below.change_current_state(None, None, None, Some((0, 768).into()));
        let _tray = passive_items(&mut h);
        open(&mut h.state, top.clone());
        let theme = h.state.config.theme.clone();
        let two_rows = FlyoutLayout::compute(&theme, 5);
        let at = (400, 768 - two_rows.height);
        let v = view(&mut h.state).expect("the flyout is open");
        (v.layout, v.at) = (two_rows, at);
        crate::backend::take_asks();
        redraw(&mut h.state);
        let asked = crate::backend::take_asks();
        let v = view(&mut h.state).expect("the flyout is open");
        let (tree, buffer) = (v.tree, v.buffer);
        let (pos, _) = h.state.scene.coords(buffer).expect("placed");
        let size = h.state.scene.buffer_size(buffer).expect("drawn");
        assert!(
            pos.y + size.h > 768,
            "the flyout's shadow reaches past TEST-1's bottom edge"
        );
        assert_eq!(
            h.state.scene.outputs_of(tree),
            vec![top],
            "the flyout's shadow stops at TEST-1's bottom edge"
        );
        assert!(
            asked.iter().all(|(o, _)| o != "TEST-2"),
            "TEST-2 is not asked: {asked:?}"
        );
        let below = reprisescene::output_rect(&below).unwrap();
        assert!(
            (h.state.scene.leaves_in(below).iter()).all(|&n| h
                .state
                .scene
                .find_data(n)
                .map(|(t, _)| t)
                != Some(tree.into())),
            "nothing of the flyout draws on TEST-2"
        );
    }
}
