use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    output::Output,
    reexports::wayland_server::{
        Resource,
        protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    },
    wayland::{
        compositor::with_states,
        shell::{
            wlr_layer::{
                Anchor, KeyboardInteractivity, Layer, LayerSurface as WlrLayerSurface,
                LayerSurfaceData, WlrLayerShellHandler, WlrLayerShellState,
            },
            xdg::PopupSurface,
        },
    },
};

use reprisescene::{SurfaceId, TreeId};

use crate::clientglass::BlurOps;
use crate::compositor::{SceneOwner, State};
use crate::glass::Backdrop;
use crate::raster::Rect;

pub struct LayerShell {
    pub state: WlrLayerShellState,
    pub surfaces: Vec<LayerSurface>,
    pub focused: Option<WlSurface>,
    /// No window had the keyboard when `focused` took it, so the desktop gets it back when the last
    /// one leaves.
    over_desktop: bool,
    /// The taskbar's keys `focused` took the keyboard from; the last one leaving hands it back.
    from_bar: Option<crate::barkeys::BarKeys>,
    /// The process of the panel the user last picked in, which closed on it, and the turn count.
    pub(crate) picked: Option<(i32, u64)>,
    usable: Vec<(Output, Rect, Rect)>,
}

impl LayerShell {
    pub fn new(dh: &smithay::reexports::wayland_server::DisplayHandle) -> LayerShell {
        LayerShell {
            state: WlrLayerShellState::new_with_filter::<State, _>(
                dh,
                crate::sandbox::filter("zwlr_layer_shell_v1"),
            ),
            surfaces: Vec::new(),
            focused: None,
            over_desktop: false,
            from_bar: None,
            picked: None,
            usable: Vec::new(),
        }
    }

    pub fn usable(&self, output: &Output, full: Rect) -> Option<Rect> {
        self.usable.iter().find(|(o, f, _)| o == output && *f == full).map(|(_, _, u)| *u)
    }
}

pub struct LayerSurface {
    pub surface: WlrLayerSurface,
    /// Layer surfaces never migrate.
    pub output: Output,
    tree: TreeId,
    node: SurfaceId,
    /// Below `node` in `tree`: the glass of the surface's blur region (`place_glass`).
    glass_tree: TreeId,
    glass: Backdrop,
    blur_ops: BlurOps,
    laid: Option<GlassKey>,
    popups: Vec<(WlSurface, SurfaceId)>,
    seen: Option<Wants>,
    pub mapped: bool,
}

impl LayerSurface {
    pub(crate) fn wl(&self) -> &WlSurface {
        self.surface.wl_surface()
    }

    fn exclusive(&self) -> bool {
        self.seen.is_some_and(|w| w.keyboard == KeyboardInteractivity::Exclusive)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Wants {
    placement: Placement,
    layer: Layer,
    keyboard: KeyboardInteractivity,
}

fn wants(ls: &WlrLayerSurface) -> Wants {
    ls.with_cached_state(|s| Wants {
        placement: Placement {
            anchor: s.anchor,
            zone: s.exclusive_zone.into(),
            edge: s.exclusive_edge,
            margin: [s.margin.top, s.margin.right, s.margin.bottom, s.margin.left],
            size: (s.size.w, s.size.h),
        },
        layer: s.layer,
        keyboard: keyboard_for(s.layer, s.keyboard_interactivity),
    })
}

/// The protocol grants exclusive keyboard focus only above windows; below them it
/// reads as on-demand.
fn keyboard_for(layer: Layer, asked: KeyboardInteractivity) -> KeyboardInteractivity {
    match (layer, asked) {
        (Layer::Background | Layer::Bottom, KeyboardInteractivity::Exclusive) => {
            KeyboardInteractivity::OnDemand
        }
        _ => asked,
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Placement {
    pub anchor: Anchor,
    /// > 0 reserves, 0 does not, -1 ignores other surfaces' zones.
    pub zone: i32,
    pub edge: Option<Anchor>,
    /// Top, right, bottom, left.
    pub margin: [i32; 4],
    /// 0 stretches between the anchors.
    pub size: (i32, i32),
}

impl Placement {
    /// Held to `full`, the output: a zone up to its longer side, margins and size up to its extent
    /// on their axis.
    pub fn clamped(self, full: Rect) -> Placement {
        let (fw, fh) = (full.width.max(0), full.height.max(0));
        let [top, right, bottom, left] = self.margin;
        Placement {
            zone: self.zone.clamp(-1, fw.max(fh)),
            margin: [
                top.clamp(-fh, fh),
                right.clamp(-fw, fw),
                bottom.clamp(-fh, fh),
                left.clamp(-fw, fw),
            ],
            size: (self.size.0.clamp(0, fw), self.size.1.clamp(0, fh)),
            ..self
        }
    }
}

pub fn place(p: &Placement, full: Rect, usable: Rect) -> Rect {
    let b = if p.zone == -1 { full } else { usable };
    let [top, right, bottom, left] = p.margin;
    let (mut w, mut h) = p.size;
    let a = p.anchor;
    let x = if w == 0 {
        w = b.width - (left + right);
        b.x + left
    } else if a.contains(Anchor::LEFT) && a.contains(Anchor::RIGHT) {
        b.x + b.width / 2 - w / 2
    } else if a.contains(Anchor::LEFT) {
        b.x + left
    } else if a.contains(Anchor::RIGHT) {
        b.x + b.width - w - right
    } else {
        b.x + b.width / 2 - w / 2
    };
    let y = if h == 0 {
        h = b.height - (top + bottom);
        b.y + top
    } else if a.contains(Anchor::TOP) && a.contains(Anchor::BOTTOM) {
        b.y + b.height / 2 - h / 2
    } else if a.contains(Anchor::TOP) {
        b.y + top
    } else if a.contains(Anchor::BOTTOM) {
        b.y + b.height - h - bottom
    } else {
        b.y + b.height / 2 - h / 2
    };
    Rect::new(x, y, w.max(0), h.max(0))
}

/// The edge the client named, else the one anchor, or the anchor with both of its neighbours.
pub fn exclusive_edge(p: &Placement) -> Option<Anchor> {
    if p.zone <= 0 {
        return None;
    }
    if p.edge.is_some_and(|e| !e.is_empty()) {
        return p.edge;
    }
    let (t, b, l, r) = (Anchor::TOP, Anchor::BOTTOM, Anchor::LEFT, Anchor::RIGHT);
    [t, b, l, r].into_iter().find(|&e| {
        let across = if e == t || e == b { l | r } else { t | b };
        p.anchor == e || p.anchor == e | across
    })
}

pub fn reserve(p: &Placement, mut usable: Rect) -> Rect {
    let [top, right, bottom, left] = p.margin;
    let z = p.zone;
    match exclusive_edge(p) {
        Some(Anchor::TOP) => {
            usable.y = usable.y.saturating_add(z.saturating_add(top));
            usable.height = usable.height.saturating_sub(z.saturating_add(top));
        }
        Some(Anchor::BOTTOM) => {
            usable.height = usable.height.saturating_sub(z.saturating_add(bottom));
        }
        Some(Anchor::LEFT) => {
            usable.x = usable.x.saturating_add(z.saturating_add(left));
            usable.width = usable.width.saturating_sub(z.saturating_add(left));
        }
        Some(Anchor::RIGHT) => {
            usable.width = usable.width.saturating_sub(z.saturating_add(right));
        }
        _ => {}
    }
    usable.width = usable.width.max(0);
    usable.height = usable.height.max(0);
    usable
}

fn raise_desktop(state: &mut State) {
    let ours: Vec<_> = (state.scene.children(state.layers.background).iter().copied())
        .filter(|&n| {
            matches!(state.scene.data(n), Some(SceneOwner::Desktop | SceneOwner::DeskWidget(_)))
        })
        .collect();
    for n in ours {
        state.scene.raise_to_top(n);
    }
}

fn tree_for(state: &State, layer: Layer) -> TreeId {
    match layer {
        Layer::Background => state.layers.background,
        Layer::Bottom => state.layers.bottom,
        Layer::Top => state.layers.top,
        Layer::Overlay => state.layers.overlay,
    }
}

impl WlrLayerShellHandler for State {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layers_shell.state
    }

    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        output: Option<WlOutput>,
        layer: Layer,
        namespace: String,
    ) {
        // The client may leave the output to us: the one under the pointer. In lock mode a
        // Console output shows only its lock: a surface naming one goes where it would with none.
        let named = output.as_ref().and_then(Output::from_resource);
        let output = (named.clone().filter(|o| crate::console::on_desk(self, o)))
            .or_else(|| self.pointer_output().filter(|o| crate::console::on_desk(self, o)))
            .or_else(|| self.first_output());
        if let (Some(asked), Some(got)) = (&named, &output)
            && asked != got
        {
            log::info!(
                "layer surface {namespace:?}: lock mode puts it on {} for {}",
                got.name(),
                asked.name()
            );
        }
        let Some(output) = output else {
            log::warn!("layer surface without an output; closing");
            surface.send_close();
            return;
        };
        let tree = self.scene.tree_create(tree_for(self, layer));
        self.scene.set_data(tree, Some(SceneOwner::Layer));
        let glass_tree = self.scene.tree_create(tree);
        crate::glass::leave_out(&mut self.scene, glass_tree);
        let node = self.scene.surface_create(tree, surface.wl_surface().clone());
        // A wallpaper surface lands in the same tree as the desktop icons and
        // would stack above them.
        if layer == Layer::Background {
            raise_desktop(self);
        }
        self.layers_shell.surfaces.push(LayerSurface {
            surface,
            output,
            tree,
            node,
            glass_tree,
            glass: Backdrop::new(),
            blur_ops: BlurOps::default(),
            laid: None,
            popups: Vec::new(),
            seen: None,
            mapped: false,
        });
    }

    fn new_popup(&mut self, _parent: WlrLayerSurface, popup: PopupSurface) {
        self.unconstrain_popup(&popup);
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        let Some(i) = self.layers_shell.surfaces.iter().position(|l| l.surface == surface) else {
            return;
        };
        let mut l = self.layers_shell.surfaces.remove(i);
        self.redraw_changed(|s| {
            // It redraws no bar, so `popup_gone` steps the bars itself.
            crate::autohideview::popup_gone(s, l.wl());
            l.glass.set(&mut s.scene, &s.glass, l.glass_tree, None);
            s.scene.destroy(l.tree);
            if s.layers_shell.focused.as_ref() == Some(l.wl()) {
                s.layers_shell.focused = None;
                s.focus_next_layer_or_top();
                s.picked_in_panel(l.wl());
            }
            arrange(s, &l.output);
        });
        // A client that hung up dropped the surface's extents before this runs.
        if l.mapped && self.scene.outputs().contains(&l.output) {
            crate::backend::schedule_on(self, &[l.output], crate::backend::Ask::Scene);
        }
    }
}

impl State {
    /// A panel's popups stay inside its output; the offsets are from the panel's origin.
    pub(crate) fn layer_popup_bounds(&self, root: &WlSurface) -> Option<(Rect, (i32, i32))> {
        let l = self.layer_of(root)?;
        let at = self.scene.position(l.tree).unwrap_or_default();
        Some((self.layout_box(Some(&l.output)), (at.x, at.y)))
    }

    /// Notes a pick in a tray panel, which closes on it.
    fn picked_in_panel(&mut self, panel: &WlSurface) {
        let client = panel.client().map(|c| c.id());
        let pid = client.as_ref().and_then(|c| self.pid_of_client(c));
        if self.turns.last_to() == Some(client.as_ref()) {
            self.layers_shell.picked = pid.zip(Some(self.turns.count()));
        }
    }

    pub(crate) fn layer_of(&self, surface: &WlSurface) -> Option<&LayerSurface> {
        self.layers_shell.surfaces.iter().find(|l| l.wl() == surface)
    }

    fn focus_next_layer_or_top(&mut self) {
        let next = (self.layers_shell.surfaces.iter())
            .filter(|_| self.front_prompt().is_none())
            .find(|l| l.mapped && l.exclusive() && on_desk(self, l))
            .map(|l| l.wl().clone());
        let from_bar = self.layers_shell.from_bar.take();
        match (next, from_bar) {
            (Some(s), _) => {
                focus_layer(self, &s);
                self.layers_shell.from_bar = from_bar;
            }
            (None, Some(k)) if self.focused.is_none() => {
                self.enter_keyboard(None);
                self.hand_back(k);
            }
            (None, _) if self.focused.is_none() && self.layers_shell.over_desktop => {
                self.enter_keyboard(None);
            }
            (None, _) => self.focus_top(),
        }
    }
}

/// Asks for frames where its scene edits show (`State::redraw_changed`) and, as a surface maps or
/// unmaps, on its output.
pub fn commit(state: &mut State, surface: &WlSurface) {
    if let Some(root) = popup_root(state, surface) {
        state.redraw_changed(|s| sync_popups(s, &root));
        return;
    }
    if state.layer_of(surface).is_some() {
        state.redraw_changed(|s| commit_layer(s, surface));
    }
}

fn commit_layer(state: &mut State, surface: &WlSurface) {
    let Some(i) = state.layers_shell.surfaces.iter().position(|l| l.wl() == surface) else {
        return;
    };
    let initial_sent = with_states(surface, |s| {
        s.data_map
            .get::<LayerSurfaceData>()
            .is_some_and(|d| d.lock().is_ok_and(|d| d.initial_configure_sent))
    });
    let now = wants(&state.layers_shell.surfaces[i].surface);
    // The initial commit carries no buffer and asks for the first configure; a
    // later null buffer unmaps.
    let has_buffer =
        with_renderer_surface_state(surface, |s| s.buffer().is_some()).unwrap_or(false);
    let l = &mut state.layers_shell.surfaces[i];
    let before = l.seen.replace(now);
    let was_mapped = l.mapped;
    l.mapped = has_buffer && initial_sent;
    let mapped = l.mapped;
    let (output, tree, wl) = (l.output.clone(), l.tree, l.wl().clone());
    if before.map(|b| b.layer) != Some(now.layer) {
        let parent = tree_for(state, now.layer);
        state.scene.reparent(tree, parent);
        if now.layer == Layer::Background {
            raise_desktop(state);
        }
    }
    if mapped && !was_mapped {
        if let Some(pid) = state.surface_pid(&wl) {
            crate::startfail::showed(pid, None);
        }
        if matches!(now.layer, Layer::Top | Layer::Overlay) {
            let zone = now.placement.clamped(state.layout_box(Some(&output))).zone;
            crate::autohideview::popup_mapped(state, &output, &wl, zone);
        }
        if now.keyboard == KeyboardInteractivity::Exclusive {
            focus_exclusive(state, &wl);
        }
        state.redraw_taskbars();
    } else if !mapped && was_mapped {
        crate::autohideview::popup_gone(state, &wl);
        state.forget_pointer_focus(&wl);
        if state.layers_shell.focused.as_ref() == Some(&wl) {
            state.layers_shell.focused = None;
            state.focus_next_layer_or_top();
        }
        state.redraw_taskbars();
    } else if mapped && before.map(|b| b.keyboard) != Some(now.keyboard) {
        update_keyboard_interactivity(state, &wl, now.keyboard);
    }
    if !initial_sent || before != Some(now) || mapped != was_mapped {
        arrange(state, &output);
    }
    place_glass(state, i);
    if mapped != was_mapped {
        crate::backend::schedule_on(state, &[output], crate::backend::Ask::Scene);
    }
    if mapped && !was_mapped {
        // A surface mapping under a resting pointer takes it at once, or its first click would land
        // on the window beneath.
        state.repoint_here();
    }
}

/// The same again leaves the glass as it is.
#[derive(PartialEq)]
struct GlassKey {
    rects: Vec<Rect>,
    at: (i32, i32),
    full: Rect,
    corner: &'static [i32],
    anchor: Anchor,
    shown: bool,
}

/// Under its committed blur region, while it is mapped and the look wants glass. A surface with
/// glass is left out of what glass blurs.
fn place_glass(state: &mut State, i: usize) {
    let full = state.layout_box(Some(&state.layers_shell.surfaces[i].output));
    let corner = state.config.theme.glass().map_or(&[][..], |g| g.corner);
    let wanted = crate::glass::wanted(&state.config);
    let State { scene, glass, layers_shell, .. } = state;
    let l = &mut layers_shell.surfaces[i];
    let at = scene.position(l.tree).unwrap_or_default();
    let size = with_renderer_surface_state(l.surface.wl_surface(), |s| s.surface_size())
        .flatten()
        .map_or((0, 0), |s| (s.w, s.h));
    let area = crate::clientglass::layer_area(size, (at.x, at.y), full);
    let rects = crate::clientglass::region(
        l.surface.wl_surface(),
        &mut l.blur_ops,
        (area.x, area.y),
        (area.width, area.height),
    );
    let key = GlassKey {
        rects: rects
            .into_iter()
            .map(|r| Rect::new(r.x + area.x, r.y + area.y, r.width, r.height))
            .collect(),
        at: (at.x, at.y),
        full,
        corner,
        anchor: wants(&l.surface).placement.anchor,
        shown: wanted && l.mapped,
    };
    if l.laid.as_ref() == Some(&key) {
        return;
    }
    let pane = key
        .shown
        .then(|| crate::clientglass::layer_pane(&key.rects, key.at, full, corner, key.anchor))
        .flatten();
    scene.set_in_backdrop(l.node, pane.is_none());
    l.glass.set(scene, glass, l.glass_tree, pane);
    l.laid = Some(key);
}

pub fn place_all_glass(state: &mut State) {
    state.redraw_changed(|s| {
        for i in 0..s.layers_shell.surfaces.len() {
            place_glass(s, i);
        }
    });
}

fn update_keyboard_interactivity(state: &mut State, wl: &WlSurface, mode: KeyboardInteractivity) {
    if mode == KeyboardInteractivity::Exclusive {
        focus_exclusive(state, wl);
    } else if state.layers_shell.focused.as_ref() == Some(wl) && mode == KeyboardInteractivity::None
    {
        state.layers_shell.focused = None;
        state.focus_next_layer_or_top();
    }
}

pub(crate) fn is_layer_or_popup(state: &State, surface: &WlSurface) -> bool {
    state.layer_of(surface).is_some() || popup_root(state, surface).is_some()
}

fn popup_root(state: &State, surface: &WlSurface) -> Option<WlSurface> {
    let kind = state.popups.find_popup(surface)?;
    let root = smithay::desktop::find_popup_root_surface(&kind).ok()?;
    state.layer_of(&root).map(|l| l.wl().clone())
}

pub fn sync_popups(state: &mut State, root: &WlSurface) {
    let Some(i) = state.layers_shell.surfaces.iter().position(|l| l.wl() == root) else {
        return;
    };
    let tree = state.layers_shell.surfaces[i].tree;
    let open = crate::window::popups::bottom_up(root);
    let mut old = std::mem::take(&mut state.layers_shell.surfaces[i].popups);
    let mut kept = Vec::new();
    for (popup, offset) in open {
        let surface = popup.wl_surface().clone();
        let node = match old.iter().position(|(s, _)| *s == surface) {
            Some(i) => old.swap_remove(i).1,
            None => state.scene.surface_create(tree, surface.clone()),
        };
        let at = offset - popup.geometry().loc;
        state.scene.set_position(node, at.x, at.y);
        state.scene.raise_to_top(node);
        kept.push((surface, node));
    }
    for (_, node) in old {
        state.scene.destroy(node);
    }
    state.layers_shell.surfaces[i].popups = kept;
}

pub fn popup_destroyed(state: &mut State, root: &WlSurface) {
    if state.layer_of(root).is_some() {
        state.redraw_changed(|s| sync_popups(s, root));
    }
}

pub fn arrange(state: &mut State, output: &Output) {
    state.redraw_changed(|s| {
        if configure(s, output) {
            s.refit_maximized();
            s.relayout_desktop();
        }
    });
}

/// In the order `configure` places them and stacks their zones. One with no initial commit yet
/// cannot be configured and is left out.
fn in_order<'a>(
    shell: &'a LayerShell,
    output: &'a Output,
) -> impl Iterator<Item = (&'a LayerSurface, Wants)> + 'a {
    [Layer::Overlay, Layer::Top, Layer::Bottom, Layer::Background]
        .into_iter()
        .flat_map(|layer| [(layer, true), (layer, false)])
        .flat_map(move |(layer, exclusive)| {
            shell.surfaces.iter().filter_map(move |l| {
                let w = l.seen?;
                (l.output == *output && w.layer == layer && (w.placement.zone > 0) == exclusive)
                    .then_some((l, w))
            })
        })
}

/// What `configure` would record for the box `full`, without configuring any.
pub fn reserved(state: &State, output: &Output, full: Rect, usable: Rect) -> Rect {
    in_order(&state.layers_shell, output)
        .filter(|(l, _)| l.mapped)
        .fold(usable, |u, (_, w)| reserve(&w.placement.clamped(full), u))
}

/// Returns whether the area left for ordinary windows changed.
fn configure(state: &mut State, output: &Output) -> bool {
    let full = state.layout_box(Some(output));
    if full.width <= 0 {
        return false;
    }
    let mut usable = crate::barplace::usable(full, &state.bar_placement(output));
    for (l, w) in in_order(&state.layers_shell, output) {
        let placement = w.placement.clamped(full);
        let b = place(&placement, full, usable);
        state.scene.set_position(l.tree, b.x, b.y);
        l.surface.with_pending_state(|s| s.size = Some((b.width, b.height).into()));
        l.surface.send_pending_configure();
        if l.mapped {
            usable = reserve(&placement, usable);
        }
    }
    // The placing may move the glass onto or off an output edge, where its corners are square.
    for i in 0..state.layers_shell.surfaces.len() {
        if state.layers_shell.surfaces[i].output == *output {
            place_glass(state, i);
        }
    }
    let shell = &mut state.layers_shell;
    match shell.usable.iter_mut().find(|(o, _, _)| o == output) {
        Some(entry) => {
            let changed = entry.2 != usable || entry.1 != full;
            *entry = (output.clone(), full, usable);
            state.toplevels.dirty |= changed;
            changed
        }
        None => {
            shell.usable.push((output.clone(), full, usable));
            state.toplevels.dirty = true;
            true
        }
    }
}

pub fn outputs_changed(state: &mut State) {
    let outputs: Vec<Output> = state.scene.outputs().to_vec();
    let gone: Vec<WlrLayerSurface> = state
        .layers_shell
        .surfaces
        .iter()
        .filter(|l| !outputs.contains(&l.output))
        .map(|l| l.surface.clone())
        .collect();
    for ls in gone {
        ls.send_close();
        state.layer_destroyed(ls);
    }
    state.layers_shell.usable.retain(|(o, _, _)| outputs.contains(o));
    for o in &outputs {
        configure(state, o);
    }
    state.refit_maximized();
    crate::lockview::refit(state);
    crate::securityview::redraw(state);
    state.redraw_all();
}

/// Focusing a window must not steal the keyboard then.
pub fn holds_keyboard(state: &State) -> bool {
    state
        .layers_shell
        .focused
        .as_ref()
        .and_then(|f| state.layer_of(f))
        .is_some_and(|l| l.mapped && l.exclusive() && on_desk(state, l))
}

/// In lock mode a Console output's surfaces stay there under its lock, apart from the remote side's
/// keyboard.
fn on_desk(state: &State, l: &LayerSurface) -> bool {
    crate::console::on_desk(state, &l.output)
}

/// Counting a popup as the layer surface it hangs from. Such a surface takes no keyboard from the
/// remote side ([`on_desk`]).
pub fn under_console_lock(state: &State, surface: &WlSurface) -> bool {
    let root = popup_root(state, surface).unwrap_or_else(|| surface.clone());
    state.layer_of(&root).is_some_and(|l| !on_desk(state, l))
}

pub fn focus_layer(state: &mut State, wl: &WlSurface) {
    if !state.layer_of(wl).is_some_and(|l| on_desk(state, l)) {
        return;
    }
    let first = state.layers_shell.focused.is_none();
    if first {
        state.layers_shell.over_desktop = state.focused.is_none();
    }
    state.layers_shell.focused = Some(wl.clone());
    state.desktop_pressed = false;
    crate::access::touch(state);
    if state.desktop_locked() {
        return;
    }
    if first {
        state.layers_shell.from_bar = state.bar_shared.keys;
    }
    state.enter_keyboard(Some(wl.clone()));
}

/// `wl` asks for the keyboard outright. A prompt keeps it, unless the user just used or started the
/// surface's program. Typing into the prompt may keep the start, but then it gives no key.
fn focus_exclusive(state: &mut State, wl: &WlSurface) {
    let front = state.front_prompt();
    let used = || {
        let now = std::time::Instant::now();
        let asks = front.and_then(|p| state.win(p)?.wl_client()).map(|c| c.id());
        let typed = state.keys_nowhere
            || asks.is_some() && state.turns.last_to().flatten() == asks.as_ref();
        wl.client().is_some_and(|c| state.turns.just_used(&c.id(), now))
            || !typed && state.started_by_user(state.surface_pid(wl))
    };
    if front.is_none() && !state.keys_nowhere || used() {
        return focus_layer(state, wl);
    }
    log::info!("a layer surface that opened by itself gets no keyboard");
}

/// Whether `surface` is a layer surface that asked for no keyboard.
pub(crate) fn takes_no_keys(state: &State, surface: &WlSurface) -> bool {
    (state.layer_of(surface).and_then(|l| l.seen))
        .is_some_and(|w| w.keyboard == KeyboardInteractivity::None)
}

pub fn press(state: &mut State, surface: &WlSurface) {
    let root = popup_root(state, surface).unwrap_or_else(|| surface.clone());
    if state
        .layer_of(&root)
        .and_then(|l| l.seen)
        .is_some_and(|w| w.keyboard != KeyboardInteractivity::None)
    {
        focus_layer(state, &root);
    }
}

/// For a reader's click on what it covers. Closes only a mapped Top or Overlay layer surface that
/// holds the keyboard outright: its client hears `closed`, and the scene drops it now.
pub fn close_flyout(state: &mut State, surface: &WlSurface) -> bool {
    let root = popup_root(state, surface).unwrap_or_else(|| surface.clone());
    let Some(l) = state.layer_of(&root) else {
        return false;
    };
    if !(l.mapped && l.exclusive()) {
        return false;
    }
    let ls = l.surface.clone();
    ls.send_close();
    state.layer_destroyed(ls);
    true
}

pub fn wants_keyboard_outright(state: &State, surface: &WlSurface) -> bool {
    state.layer_of(surface).is_some_and(|l| l.mapped && l.exclusive())
}

pub fn is_mapped_layer(state: &State, surface: &WlSurface) -> bool {
    state.layer_of(surface).is_some_and(|l| l.mapped)
}

impl State {
    fn forget_pointer_focus(&mut self, surface: &WlSurface) {
        let pointer = self.pointer();
        if pointer.current_focus().is_some_and(|f| f == *surface) {
            let p = self.pointer_location();
            self.pointer_motion(None, p, smithay::backend::input::InputTime::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::take_asked_outputs;
    use reprisekit::taskbar::Edge;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1, zwlr_layer_surface_v1,
    };

    fn bar(anchor: Anchor, zone: i32, size: (i32, i32)) -> Placement {
        Placement { anchor, zone, size, ..Placement::default() }
    }

    const FULL: Rect = Rect::new(0, 0, 1920, 1080);

    fn after_bar(edge: Edge) -> Rect {
        crate::barplace::usable(FULL, &crate::barplace::place(FULL, edge, 40))
    }

    #[test]
    fn a_bottom_panel_sits_above_the_taskbar_strip() {
        let usable = after_bar(Edge::Bottom);
        let mut p = bar(Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT, 24, (0, 24));
        p.margin = [0, 0, 6, 0];
        assert_eq!(place(&p, FULL, usable), Rect::new(0, 1010, 1920, 24));
        assert_eq!(reserve(&p, usable), Rect::new(0, 0, 1920, 1010));
    }

    #[test]
    fn panels_stack_inside_what_a_top_taskbar_leaves() {
        let usable = after_bar(Edge::Top);
        let p = bar(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT, 30, (0, 30));
        assert_eq!(place(&p, FULL, usable), Rect::new(0, 40, 1920, 30), "under the bar");
        assert_eq!(reserve(&p, usable), Rect::new(0, 70, 1920, 1010));
        let p = bar(Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT, 24, (0, 24));
        assert_eq!(place(&p, FULL, usable), Rect::new(0, 1056, 1920, 24));
        assert_eq!(reserve(&p, usable), Rect::new(0, 40, 1920, 1016));
    }

    #[test]
    fn a_zone_of_minus_one_covers_the_whole_output() {
        let usable = Rect::new(0, 30, 1920, 1010);
        let p = bar(Anchor::all(), -1, (0, 0));
        assert_eq!(place(&p, FULL, usable), FULL);
        assert_eq!(reserve(&p, usable), usable);
    }

    #[test]
    fn an_unanchored_surface_is_centred_and_reserves_nothing() {
        let p = bar(Anchor::empty(), 50, (200, 100));
        assert_eq!(place(&p, FULL, FULL), Rect::new(860, 490, 200, 100));
        assert_eq!(exclusive_edge(&p), None);
        assert_eq!(reserve(&p, FULL), FULL);
    }

    #[test]
    fn a_huge_zone_leaves_an_empty_usable_area_not_a_negative_one() {
        let p = bar(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT, 5000, (0, 30));
        assert_eq!(reserve(&p, FULL).height, 0);
        assert_eq!(reserve(&p.clamped(FULL), FULL).height, 0);
        let p = bar(Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM, 5000, (48, 0));
        assert_eq!(reserve(&p, FULL).width, 0);
    }

    #[test]
    fn an_overflowing_margin_does_not_panic() {
        let mut p = bar(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT, i32::MAX, (0, 30));
        p.margin = [1, 0, 0, 0];
        assert_eq!(reserve(&p, FULL).height, 0);
        let mut p = bar(Anchor::TOP | Anchor::LEFT, 0, (i32::MIN, i32::MAX));
        p.margin = [i32::MAX, i32::MIN, i32::MAX, i32::MAX];
        let p = p.clamped(FULL);
        assert_eq!(p.size, (0, 1080));
        let b = place(&p, FULL, FULL);
        assert!(b.width >= 0 && b.height >= 0, "a rect of no negative size: {b:?}");
    }

    #[test]
    fn the_exclusive_edge_comes_from_the_anchors_or_the_client() {
        let left = bar(Anchor::LEFT | Anchor::TOP | Anchor::BOTTOM, 48, (48, 0));
        assert_eq!(exclusive_edge(&left), Some(Anchor::LEFT));
        assert_eq!(reserve(&left, FULL), Rect::new(48, 0, 1872, 1080));
        let mut corner = bar(Anchor::TOP | Anchor::RIGHT, 20, (100, 20));
        assert_eq!(exclusive_edge(&corner), None);
        corner.edge = Some(Anchor::RIGHT);
        assert_eq!(reserve(&corner, FULL), Rect::new(0, 0, 1900, 1080));
    }

    #[test]
    fn a_background_surface_asking_for_the_keyboard_outright_lets_a_window_take_it() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        h.map_exclusive_layer(&mut c, zwlr_layer_shell_v1::Layer::Background);
        h.state.focus_window(t.id);
        let want = h.state.win(t.id).map(|w| w.wl_surface().clone());
        let got = h.state.keyboard().current_focus();
        assert_eq!(got, want);
    }

    #[test]
    fn a_closing_flyout_gives_the_keyboard_back_to_what_held_it_before() {
        let (mut h, _c, t) = crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        let window = h.state.win(t.id).map(|w| w.wl_surface().clone());
        let held = |h: &crate::harness::Harness| h.state.keyboard().current_focus();
        for desktop in [false, true] {
            if desktop {
                h.state.focus_desktop();
            } else {
                h.state.focus_window(t.id);
            }
            let mut applet = h.connect();
            h.map_flyout(&mut applet);
            assert_ne!(held(&h), window, "the flyout takes the keyboard");
            applet.hang_up();
            h.dispatch();
            let want = if desktop { None } else { window.clone() };
            assert_eq!(held(&h), want, "desktop {desktop}: the keyboard goes back");
        }
    }

    #[test]
    fn a_prompt_keeps_the_keyboard_from_a_surface_the_user_neither_used_nor_started() {
        use crate::harness::{Harness, TestClient, Toplevel, keys::KEY_S};
        use zwlr_layer_surface_v1::KeyboardInteractivity as Keys;
        const PANEL: i32 = i32::MAX - 871;
        type Then = fn(&mut Harness, &TestClient, &mut TestClient, Toplevel);
        fn started(h: &mut Harness, _: &TestClient, _: &mut TestClient, _: Toplevel) {
            h.state.input_to_reprise();
            crate::mapfocus::grant(PANEL, h.state.turns.count());
        }
        fn typed(h: &mut Harness, c: &TestClient, p: &mut TestClient, prompt: Toplevel) {
            started(h, c, p, prompt);
            h.tap_key(KEY_S);
            assert!(h.state.started_by_user(Some(PANEL)), "the start stands");
        }
        fn half_typed(h: &mut Harness, c: &TestClient, p: &mut TestClient, prompt: Toplevel) {
            typed(h, c, p, prompt);
            h.state.set_tag(prompt.id, reprisebus::tagmark::WITHDRAWN);
            p.destroy(prompt);
            h.roundtrip(p);
            assert!(h.state.keys_nowhere);
        }
        let rows: [(&str, Then, bool); 5] = [
            ("opened by itself", |_, _, _, _| {}, false),
            (
                "clicked",
                |h, c, _, _| h.state.pressed_into(Some(&c.server), Default::default()),
                true,
            ),
            ("started", started, true),
            ("started, and typed into its box", typed, false),
            ("started, and its box gone half typed", half_typed, false),
        ];
        let agents = [crate::mapfocus::TEST_PROMPT_PID, crate::mapfocus::TEST_PROMPTER_PID];
        for (by, (what, then, takes)) in agents.into_iter().flat_map(|by| rows.map(|r| (by, r))) {
            let mut h = Harness::new();
            h.output("TEST-1", 1024, 768);
            let mut p = h.connect_as(by);
            let asker = reprisebus::asker::Asker::process(PANEL as u32).onto("");
            let tag = reprisebus::tagmark::PASSWORD.onto(&asker);
            let prompt = h.map_dialog(&mut p, "reprise.polkit", None, &tag, (300, 150));
            if let Some(arm) = h.state.keyring_grant.arm_of(prompt.id) {
                arm.focused(std::time::Instant::now() - reprisekit::controls::form::CONSENT_ARM);
            }
            let mut c = h.connect_as(PANEL);
            then(&mut h, &c, &mut p, prompt);
            let held = h.state.keyboard().current_focus();
            let overlay = zwlr_layer_shell_v1::Layer::Overlay;
            let (surface, layer) = h.map_exclusive_layer_on(&mut c, None, overlay);
            let kept = |h: &Harness| h.state.keyboard().current_focus() == held;
            assert_eq!(kept(&h), !takes, "{by} {what}, mapping");
            for keys in [Keys::None, Keys::Exclusive] {
                layer.set_keyboard_interactivity(keys);
                surface.commit();
                h.roundtrip(&mut c);
            }
            assert_eq!(kept(&h), !takes, "{by} {what}, asking later");
            if takes || held.is_none() {
                continue;
            }
            let mut menu = h.connect();
            h.state.pressed_into(Some(&menu.server), Default::default());
            h.map_flyout(&mut menu);
            assert!(!kept(&h), "a menu opened by a click");
            menu.hang_up();
            h.dispatch();
            assert!(kept(&h), "that menu closed");
        }
    }

    fn glass_config(more: &str) -> crate::config::Config {
        crate::config::Config::parse(&format!("[appearance]\ninterface = \"glass\"\n{more}"))
            .unwrap()
    }

    /// 8 px wide round the panel at (724, 200) 300x400, flush with a 1024 px output's right edge.
    const RING: [(i32, i32, i32, i32); 4] =
        [(724, 200, 300, 8), (724, 592, 300, 8), (724, 208, 8, 384), (1016, 208, 8, 384)];

    /// The first layer surface's glass pane and whether the surface still lies in the backdrop.
    fn layer_glass(h: &crate::harness::Harness) -> (Option<crate::glass::Pane>, bool) {
        let l = &h.state.layers_shell.surfaces[0];
        (l.glass.pane().cloned(), h.state.scene.in_backdrop(l.node))
    }

    #[test]
    fn a_flyouts_blur_region_under_glass_gets_glass_with_every_corner_cut() {
        let (mut h, mut c) =
            crate::harness::Harness::with_config(glass_config("")).screen_and_client();
        let s = h.map_flyout(&mut c);
        assert_eq!(layer_glass(&h), (None, true), "no region, no glass");
        let _effect = h.set_blur_region(&mut c, &s, &RING);
        let pane = layer_glass(&h).0.expect("glass under the region");
        assert_eq!(pane.shapes.len(), 1);
        let shape = pane.shapes[0];
        assert_eq!(shape.rect, Rect::new(724, 200, 300, 400));
        assert!(!shape.corner.is_empty(), "the corners are rounded");
        let square = [shape.square_top, shape.square_right, shape.square_bottom, shape.square_left];
        assert_eq!(square, [false; 4], "a full-output surface is on no edge");
        assert_eq!(pane.holes, vec![Rect::new(732, 208, 284, 384)]);
        assert_eq!(c.side.blur_offers, [true]);
    }

    #[test]
    fn a_layer_surface_with_glass_leaves_the_backdrop_until_its_region_goes() {
        let (mut h, mut c) =
            crate::harness::Harness::with_config(glass_config("")).screen_and_client();
        let s = h.map_exclusive_layer(&mut c, zwlr_layer_shell_v1::Layer::Top);
        let l = &h.state.layers_shell.surfaces[0];
        let scene = &h.state.scene;
        assert!(
            scene.in_backdrop(h.state.layers.top) && scene.in_backdrop(l.tree),
            "glass above blurs the top layer"
        );
        let (_manager, effect) = h.set_blur_region(&mut c, &s, &RING);
        assert!(matches!(layer_glass(&h), (Some(_), false)));
        h.reset_blur_region(&mut c, &s, &effect, None);
        assert_eq!(layer_glass(&h), (None, true), "a null region");
        h.reset_blur_region(&mut c, &s, &effect, Some(&RING));
        assert!(matches!(layer_glass(&h), (Some(_), false)));
        effect.destroy();
        s.commit();
        h.roundtrip(&mut c);
        assert_eq!(layer_glass(&h), (None, true), "the effect destroyed");
    }

    #[test]
    fn an_unmapped_layer_surface_drops_its_glass() {
        let (mut h, mut c) =
            crate::harness::Harness::with_config(glass_config("")).screen_and_client();
        let s = h.map_exclusive_layer(&mut c, zwlr_layer_shell_v1::Layer::Top);
        let _effect = h.set_blur_region(&mut c, &s, &RING);
        assert!(layer_glass(&h).0.is_some());
        s.attach(None, 0, 0);
        s.commit();
        // Not a roundtrip: the harness client would answer the fresh initial configure with a
        // buffer and none of the state the unmap reset.
        c.queue.flush().expect("client flush");
        h.dispatch();
        assert_eq!(layer_glass(&h), (None, true));
    }

    #[test]
    fn a_layer_surface_destroyed_with_glass_takes_its_glass_along() {
        let (mut h, mut c) =
            crate::harness::Harness::with_config(glass_config("")).screen_and_client();
        let (s, layer) = h.map_exclusive_layer_on(&mut c, None, zwlr_layer_shell_v1::Layer::Top);
        let _effect = h.set_blur_region(&mut c, &s, &RING);
        let live = h.state.glass.live_glasses();
        layer.destroy();
        s.destroy();
        h.roundtrip(&mut c);
        assert!(h.state.layers_shell.surfaces.is_empty());
        assert_eq!(h.state.glass.live_glasses(), live - 1);
    }

    #[test]
    fn a_commit_with_the_same_region_in_the_same_place_keeps_the_laid_glass() {
        let (mut h, mut c) =
            crate::harness::Harness::with_config(glass_config("")).screen_and_client();
        let s = h.map_flyout(&mut c);
        let (_manager, effect) = h.set_blur_region(&mut c, &s, &RING);
        let laid = |h: &crate::harness::Harness| {
            let key = h.state.layers_shell.surfaces[0].laid.as_ref();
            key.expect("laid").rects.as_ptr()
        };
        let kept = laid(&h);
        s.commit();
        h.roundtrip(&mut c);
        assert_eq!(laid(&h), kept, "the same inputs lay nothing again");
        h.reset_blur_region(&mut c, &s, &effect, Some(&[(10, 10, 50, 50)]));
        let pane = layer_glass(&h).0.expect("glass");
        assert_eq!(pane.shapes[0].rect, Rect::new(10, 10, 50, 50));
    }

    #[test]
    fn no_glass_goes_under_a_layer_surface_in_classic_or_with_transparency_off() {
        let classic = crate::config::Config::parse("").unwrap();
        let clear = glass_config("[glass]\ntransparency = false\n");
        for config in [classic, clear] {
            let (mut h, mut c) = crate::harness::Harness::with_config(config).screen_and_client();
            let s = h.map_flyout(&mut c);
            let _effect = h.set_blur_region(&mut c, &s, &RING);
            assert_eq!(layer_glass(&h), (None, true));
            assert_eq!(c.side.blur_offers, [false]);
        }
    }

    #[test]
    fn a_switch_to_classic_and_back_drops_and_restores_the_glass_and_tells_the_client() {
        let (mut h, mut c) =
            crate::harness::Harness::with_config(glass_config("")).screen_and_client();
        let s = h.map_flyout(&mut c);
        let _effect = h.set_blur_region(&mut c, &s, &RING);
        let classic = crate::config::Config::parse("[appearance]\ninterface = \"classic\"\n");
        crate::configwatch::reload(&mut h.state, classic.unwrap());
        h.roundtrip(&mut c);
        assert_eq!(layer_glass(&h), (None, true));
        assert_eq!(c.side.blur_offers, [true, false]);
        crate::configwatch::reload(&mut h.state, glass_config(""));
        h.roundtrip(&mut c);
        assert!(layer_glass(&h).0.is_some(), "Glass lays it again");
        assert_eq!(c.side.blur_offers, [true, false, true]);
        let clear = glass_config("[glass]\ntransparency = false\n");
        crate::configwatch::reload(&mut h.state, clear);
        h.roundtrip(&mut c);
        assert_eq!(layer_glass(&h), (None, true), "transparency off");
        assert_eq!(c.side.blur_offers, [true, false, true, false]);
    }

    /// Two outputs with the pointer on TEST-1, where a panel that names no output lands.
    fn two_outputs() -> crate::harness::Harness {
        let mut h = crate::harness::Harness::new();
        h.output("TEST-1", 1024, 768);
        h.output("TEST-2", 1024, 768);
        h.pointer_to(100.0, 100.0);
        h
    }

    #[test]
    fn a_flyout_asks_for_frames_only_on_its_output() {
        let mut h = two_outputs();
        let mut c = h.connect();
        take_asked_outputs();
        h.map_flyout(&mut c);
        assert_eq!(take_asked_outputs(), ["TEST-1"]);
        c.hang_up();
        h.dispatch();
        assert!(h.state.layers_shell.surfaces.is_empty());
        assert_eq!(take_asked_outputs(), ["TEST-1"]);
    }

    #[test]
    fn a_panels_menu_asks_for_frames_only_on_its_output() {
        let mut h = two_outputs();
        let mut c = h.connect();
        take_asked_outputs();
        let menu = h.map_layer_popup(&mut c, 120, 90);
        let shown = h.state.layers_shell.surfaces.iter().map(|l| l.popups.len());
        assert_eq!(shown.sum::<usize>(), 1);
        assert_eq!(take_asked_outputs(), ["TEST-1"]);
        c.hide_popup(&menu);
        h.roundtrip(&mut c);
        let shown = h.state.layers_shell.surfaces.iter().map(|l| l.popups.len());
        assert_eq!(shown.sum::<usize>(), 0);
        assert_eq!(take_asked_outputs(), ["TEST-1"]);
    }

    #[test]
    fn a_menu_opened_from_a_menu_draws_over_it() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        // Topmost first.
        let drawn = |h: &crate::harness::Harness| {
            // A menu centred on the panel's corner reaches past the screen.
            let area = smithay::utils::Rectangle::new((-200, -200).into(), (1400, 1200).into());
            h.state.scene.leaves_in(area)
        };
        for on_panel in [false, true] {
            let before = drawn(&h);
            let menu = match on_panel {
                true => h.map_layer_popup(&mut c, 120, 90),
                false => h.map_popup_ungrabbed(&mut c, t, (100, 80)),
            };
            let with_menu = drawn(&h);
            let below = with_menu.iter().find(|n| !before.contains(n)).expect("the menu shows");
            let over = c.popup_on(&menu.xdg);
            over.surface.commit();
            h.roundtrip(&mut c);
            c.draw(&over.surface, 1, 1);
            h.roundtrip(&mut c);
            let now = drawn(&h);
            let at = |found: Option<usize>| found.expect("it shows");
            let submenu = at(now.iter().position(|n| !with_menu.contains(n)));
            assert!(submenu < at(now.iter().position(|n| n == below)), "on a panel: {on_panel}");
        }
    }

    #[test]
    fn a_flyout_opened_from_the_bars_keys_gives_the_keyboard_back_to_the_window_it_came_from() {
        let (mut h, mut c, t) =
            crate::harness::Harness::new().screen_and_window("test.app", 300, 200);
        h.roundtrip(&mut c);
        h.state.focus_taskbar(true);
        assert!(h.state.bar_shared.keys.is_some(), "the tray has the keyboard");
        let mut applet = h.connect();
        h.map_flyout(&mut applet);
        assert!(h.state.bar_shared.keys.is_none());
        applet.hang_up();
        h.dispatch();
        assert_eq!(h.state.focused, Some(t.id));
        let held = h.state.keyboard().current_focus();
        let window = h.state.win(t.id).map(|w| w.wl_surface().clone());
        assert_eq!(held, window);
    }
}
